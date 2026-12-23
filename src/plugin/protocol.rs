use buildc_plugin::message::{
    Ask, Choice as Offered, Chosen, Field as Asked, FieldKind, FromPlugin, Hello, Hook, HookInput,
    Map, Progress, ToPlugin, Value, MAX_ANSWER, MAX_LINE, VERSION,
};
use common::prompt::Prompt;
use common::ui::{Choice, Field, Filled, Kind};
use common::Error as PromptError;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, IsTerminal, Read, Write};
use std::process::{Child, ExitStatus};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

/// buildc waits only this long for a plugin that broke the protocol because such a plugin may ignore the cancel.
const AFTER_ERROR: Duration = Duration::from_secs(6);

const QUEUED_LINES: usize = 16;

pub(crate) enum Ended {
    Exited {
        status: ExitStatus,
        answer: Option<Value>,
    },
    Cancelled,
    Stopped,
}

enum Answered {
    Value(Value),
    Refused(String),
    Cancelled,
}

#[derive(Clone, Copy)]
struct Cancel {
    at: Instant,
    interrupts: usize,
}

enum Talk {
    Done {
        refused: Option<String>,
        answer: Option<Value>,
    },
    Cancelled(Cancel),
    Stopped,
}

enum Waited {
    Exited(ExitStatus),
    Interrupted,
    TimedOut,
}

type Said = Result<Option<String>, String>;

pub(crate) fn serve(
    child: &mut Child,
    plugin: &str,
    prompt: &Prompt,
    hook: Option<HookInput>,
    options: Map<String, Value>,
) -> Result<Ended, String> {
    let signals = crate::sys::Signals::caught()?;
    let interrupts = || signals.interrupts();
    let mut to = child
        .stdin
        .take()
        .expect("the launcher pipes the plugin's stdin");
    let from = child
        .stdout
        .take()
        .expect("the launcher pipes the plugin's stdout");
    let errors = child
        .stderr
        .take()
        .expect("the launcher pipes the plugin's stderr");
    // The stderr relay and the drawn questions take turns at the terminal through this lock. A plugin's stderr line then never lands inside a drawn question.
    let turn = Arc::new(Mutex::new(()));
    let held = Arc::clone(&turn);
    let name = plugin.to_string();
    let draws = prompt.draws();
    let relay = std::thread::spawn(move || {
        relay_errors(errors, &mut std::io::stderr(), &held, &name, draws)
    });
    // A hook's answer line may reach MAX_ANSWER. A queue of one line bounds the memory that a hook's output holds.
    let (queued, limit) = match hook {
        Some(_) => (1, MAX_ANSWER),
        None => (QUEUED_LINES, MAX_LINE),
    };
    let (said_to, said) = mpsc::sync_channel(queued);
    let name = plugin.to_string();
    let kind = hook.as_ref().map(|input| input.hook);
    std::thread::spawn(move || read_lines(BufReader::new(from), &said_to, &name, limit));
    send(&mut to, &hello(prompt, hook, options).line(), plugin)?;
    let talked = talk(&mut to, &said, plugin, prompt, &turn, interrupts, kind);
    drop(to);
    let ended = match talked {
        Ok(Talk::Done { refused, answer }) => {
            let status = child
                .wait()
                .map_err(|err| format!("plugin `{plugin}` did not finish: {err}"))?;
            if let Some(refused) = refused {
                return Err(format!(
                    "plugin `{plugin}` ended after buildc refused its question: {refused}"
                ));
            }
            Ended::Exited { status, answer }
        }
        Ok(Talk::Cancelled(cancel)) => match waited(child, plugin, cancel, &interrupts, None)? {
            Waited::Exited(status) => cancelled(status, plugin)?,
            Waited::Interrupted => return Ok(stopped(child, plugin)),
            Waited::TimedOut => {
                unreachable!("a wait with no limit ends only at an exit or a Ctrl-C")
            }
        },
        Ok(Talk::Stopped) => return Ok(stopped(child, plugin)),
        Err(said) => {
            let cancel = Cancel {
                at: Instant::now(),
                interrupts: interrupts(),
            };
            if !matches!(
                waited(child, plugin, cancel, &interrupts, Some(AFTER_ERROR))?,
                Waited::Exited(_)
            ) {
                stopped(child, plugin);
            }
            return Err(said);
        }
    };
    // A process that the launcher left behind can hold the plugin's stderr open. buildc waits for the stderr relay for a short time and then leaves the relay running.
    let since = Instant::now();
    while !relay.is_finished() && since.elapsed() < Duration::from_secs(1) {
        std::thread::sleep(Duration::from_millis(20));
    }
    if relay.is_finished() {
        relay
            .join()
            .map_err(|_| format!("the stderr relay of plugin `{plugin}` panicked"))?;
    }
    Ok(ended)
}

fn hello(prompt: &Prompt, hook: Option<HookInput>, options: Map<String, Value>) -> Hello {
    let kind = hook.as_ref().map(|input| input.hook);
    Hello {
        buildc: env!("CARGO_PKG_VERSION").to_string(),
        versions: vec![VERSION],
        terminal: prompt.asks() && refusal(kind).is_none(),
        hook,
        options,
    }
}

fn read_lines(mut from: impl BufRead, said: &mpsc::SyncSender<Said>, plugin: &str, limit: usize) {
    loop {
        let next = line(&mut from, plugin, limit);
        let last = !matches!(next, Ok(Some(_)));
        if said.send(next).is_err() || last {
            return;
        }
    }
}

fn talk(
    to: &mut impl Write,
    said: &mpsc::Receiver<Said>,
    plugin: &str,
    prompt: &Prompt,
    turn: &Mutex<()>,
    interrupts: impl Fn() -> usize,
    hook: Option<Hook>,
) -> Result<Talk, String> {
    let mut cancel = None;
    let mut refused = None;
    let mut answer = None;
    let first = match next(said, to, plugin, &interrupts, &mut cancel)? {
        Next::Line(first) => first,
        Next::Closed => return Ok(Talk::Done { refused, answer }),
        Next::Stopped => return Ok(Talk::Stopped),
    };
    let mut failed = |said: String| {
        stop(to, plugin);
        said
    };
    let chosen = match Chosen::parse(&first) {
        Ok(chosen) => chosen,
        Err(err) => return Err(failed(format!("plugin `{plugin}` did not start the plugin protocol: its first line on stdout is not its version ({}); a plugin writes its own output to stderr", cleaned(&err)))),
    };
    if chosen.v != VERSION {
        return Err(failed(format!(
            "plugin `{plugin}` needs plugin protocol {} and this buildc supports plugin protocol {VERSION}; update buildc",
            chosen.v
        )));
    }
    loop {
        let line = match next(said, to, plugin, &interrupts, &mut cancel)? {
            Next::Line(line) => line,
            Next::Closed => break,
            Next::Stopped => return Ok(Talk::Stopped),
        };
        let message = match FromPlugin::parse(&line) {
            Ok(message) => message,
            Err(err) => {
                stop(to, plugin);
                return Err(format!("plugin `{plugin}` wrote a line on stdout that is not a protocol message ({}); a plugin writes its own output to stderr", cleaned(&err)));
            }
        };
        let _turn = turn
            .lock()
            .map_err(|_| "the stderr relay panicked while it wrote".to_string())?;
        match message {
            FromPlugin::Question(question) if cancel.is_some() => {
                let reply = ToPlugin::Refused {
                    id: question.id,
                    refused: "the user cancelled the call".to_string(),
                };
                send(to, &reply.line(), plugin).ok();
            }
            FromPlugin::Question(question) => {
                let reply = match refusal(hook).map_or_else(
                    || answered(prompt, plugin, &question.ask),
                    |reason| Ok(Answered::Refused(reason.to_string())),
                )? {
                    Answered::Value(answer) => ToPlugin::Answer {
                        id: question.id,
                        answer,
                    },
                    Answered::Refused(reason) => {
                        eprintln!("{plugin} · {}: {reason}", question.ask.text());
                        refused = Some(reason.clone());
                        ToPlugin::Refused {
                            id: question.id,
                            refused: reason,
                        }
                    }
                    Answered::Cancelled => {
                        cancel_by_user(to, plugin);
                        cancel = Some(Cancel {
                            at: Instant::now(),
                            interrupts: interrupts(),
                        });
                        continue;
                    }
                };
                let sent = send(to, &reply.line(), plugin);
                // A plugin can end without reading a refusal. The refusal then tells the user why the call ended.
                if !matches!(reply, ToPlugin::Refused { .. }) {
                    sent?;
                }
            }
            FromPlugin::Note(note) => eprintln!("{plugin} · {note}"),
            FromPlugin::Progress(progress) => eprintln!("{plugin} · {}", progressed(&progress)),
            FromPlugin::Answer(_) if hook.is_none() => {
                stop(to, plugin);
                return Err(format!(
                    "plugin `{plugin}` sent an answer; only a hook sends one"
                ));
            }
            FromPlugin::Answer(_) if answer.is_some() => {
                stop(to, plugin);
                return Err(format!(
                    "plugin `{plugin}` sent a second answer to its hook"
                ));
            }
            FromPlugin::Answer(given) => answer = Some(given),
        }
    }
    Ok(match cancel {
        Some(cancel) => Talk::Cancelled(cancel),
        None => Talk::Done { refused, answer },
    })
}

fn refusal(hook: Option<Hook>) -> Option<&'static str> {
    match hook {
        Some(Hook::Generate) => Some("a `generate` hook may not ask a question because `verify` must reproduce its files; a value that changes a generated file belongs in an option"),
        Some(Hook::Check) | None => None,
    }
}

enum Next {
    Line(String),
    Closed,
    Stopped,
}

fn next(
    said: &mpsc::Receiver<Said>,
    to: &mut impl Write,
    plugin: &str,
    interrupts: &impl Fn() -> usize,
    cancel: &mut Option<Cancel>,
) -> Result<Next, String> {
    loop {
        let count = interrupts();
        match cancel {
            None if count > 1 => {
                below_ctrl_c();
                return Ok(Next::Stopped);
            }
            None if count > 0 => {
                below_ctrl_c();
                cancel_by_user(to, plugin);
                *cancel = Some(Cancel {
                    at: Instant::now(),
                    interrupts: count,
                });
            }
            Some(sent) if count > sent.interrupts => {
                below_ctrl_c();
                return Ok(Next::Stopped);
            }
            None | Some(_) => {}
        }
        match said.recv_timeout(Duration::from_millis(50)) {
            Ok(Ok(Some(line))) => return Ok(Next::Line(line)),
            Ok(Ok(None)) | Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(Next::Closed),
            Ok(Err(said)) => return Err(said),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

fn line(from: &mut impl BufRead, plugin: &str, limit: usize) -> Said {
    let mut said = String::new();
    let bound = u64::try_from(limit + 1).expect("the line limit fits in 64 bits");
    let read = from
        .by_ref()
        .take(bound)
        .read_line(&mut said)
        .map_err(|err| format!("the stdout of plugin `{plugin}`: {err}"))?;
    if read == 0 {
        return Ok(None);
    }
    if !said.ends_with('\n') && said.len() > limit {
        return Err(format!(
            "plugin `{plugin}` wrote a line on stdout longer than {limit} bytes"
        ));
    }
    Ok(Some(said.trim_end_matches(['\n', '\r']).to_string()))
}

fn send(to: &mut impl Write, said: &str, plugin: &str) -> Result<(), String> {
    writeln!(to, "{said}")
        .and_then(|()| to.flush())
        .map_err(|err| format!("the stdin of plugin `{plugin}`: {err}"))
}

/// The terminal echoes `^C` with no line end. buildc starts its next line below the echo.
fn below_ctrl_c() {
    if std::io::stderr().is_terminal() {
        eprintln!();
    }
}

fn cancel_by_user(to: &mut impl Write, plugin: &str) {
    eprintln!("{plugin} has been cancelled and is cleaning up before terminating. To terminate the operation before it finishes, press Ctrl + C now.");
    send(to, &ToPlugin::Cancel.line(), plugin).ok();
}

fn stop(to: &mut impl Write, plugin: &str) {
    eprintln!("stopping plugin `{plugin}`; press Ctrl-C again to stop it now");
    send(to, &ToPlugin::Cancel.line(), plugin).ok();
}

fn cancelled(status: ExitStatus, plugin: &str) -> Result<Ended, String> {
    match status.code() {
        Some(0) => Ok(Ended::Cancelled),
        Some(buildc_plugin::OVERRAN) => Err(format!(
            "plugin `{plugin}` still ran {} seconds after the cancel and its own limit ended it",
            buildc_plugin::CLEANUP.as_secs()
        )),
        Some(code) => Err(format!(
            "plugin `{plugin}` exited {code} while it cleaned up after the cancel"
        )),
        None => Err(format!(
            "plugin `{plugin}` ended on a signal while it cleaned up after the cancel"
        )),
    }
}

fn waited(
    child: &mut Child,
    plugin: &str,
    cancel: Cancel,
    interrupts: &impl Fn() -> usize,
    limit: Option<Duration>,
) -> Result<Waited, String> {
    loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|err| format!("plugin `{plugin}`: {err}"))?
        {
            return Ok(Waited::Exited(status));
        }
        if interrupts() > cancel.interrupts {
            below_ctrl_c();
            return Ok(Waited::Interrupted);
        }
        if limit.is_some_and(|limit| cancel.at.elapsed() >= limit) {
            return Ok(Waited::TimedOut);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn stopped(child: &Child, plugin: &str) -> Ended {
    if let Err(err) = crate::sys::signal_group(child.id(), libc::SIGTERM) {
        // If the launcher group has already ended, then killpg returns ESRCH.
        // If the launcher runs as root, then killpg can return EPERM.
        if !matches!(err.raw_os_error(), Some(libc::ESRCH | libc::EPERM)) {
            eprintln!("buildc could not signal the launcher of plugin `{plugin}`: {err}");
        }
    }
    eprintln!("buildc stopped waiting for plugin `{plugin}` before its cleanup finished");
    Ended::Stopped
}

fn answered(prompt: &Prompt, plugin: &str, ask: &Ask) -> Result<Answered, String> {
    if !prompt.asks() {
        return Ok(unasked(plugin, ask));
    }
    let question = framed(plugin, ask.text());
    let asked = match ask {
        Ask::Confirm {
            yes, no, default, ..
        } => prompt
            .confirm_current(&question, yes, no, *default)
            .map(Value::Bool),
        Ask::Choose {
            choices, default, ..
        } => {
            let at = default
                .as_deref()
                .and_then(|value| choices.iter().position(|choice| choice.value == value));
            match prompt.choose_current(&question, &offered(choices), at.unwrap_or(0)) {
                Ok(Some(at)) => Ok(Value::String(choices[at].value.clone())),
                Ok(None) => Err(PromptError::Cancelled),
                Err(err) => Err(err),
            }
        }
        Ask::Multi {
            choices, default, ..
        } => {
            let on: Vec<usize> = choices
                .iter()
                .enumerate()
                .filter(|(_, choice)| default.contains(&choice.value))
                .map(|(at, _)| at)
                .collect();
            match prompt.choose_many(&question, &offered(choices), &on) {
                Ok(common::ui::Answer::Chosen(chosen)) => Ok(Value::Array(
                    chosen
                        .into_iter()
                        .map(|at| Value::String(choices[at].value.clone()))
                        .collect(),
                )),
                Ok(common::ui::Answer::Cancelled) => Err(PromptError::Cancelled),
                Err(err) => Err(err),
            }
        }
        Ask::Line {
            default,
            placeholder,
            ..
        } => match placeholder {
            Some(placeholder) => {
                prompt.text_with_placeholder(None, &question, placeholder, "", default.as_deref())
            }
            None => prompt.text(None, &question, "", default.as_deref()),
        }
        .map(Value::String),
        Ask::Secret { text, twice } => {
            let field = Asked {
                id: String::new(),
                label: text.clone(),
                kind: FieldKind::Secret { twice: *twice },
                about: None,
                optional: false,
            };
            return form(prompt, &question, std::slice::from_ref(&field)).map(
                |filled| match filled {
                    Answered::Value(Value::Object(mut values)) => Answered::Value(
                        values
                            .remove("")
                            .expect("the secret form returns its one required field"),
                    ),
                    other => other,
                },
            );
        }
        Ask::Form { fields, .. } => return form(prompt, &question, fields),
    };
    match asked {
        Ok(answer) => Ok(Answered::Value(answer)),
        Err(PromptError::Cancelled | PromptError::Interrupted) => Ok(Answered::Cancelled),
        Err(PromptError::Failed(said)) => Ok(Answered::Refused(said)),
    }
}

fn unasked(plugin: &str, ask: &Ask) -> Answered {
    let default = match ask {
        Ask::Confirm { default, .. } => Some(Value::Bool(*default)),
        Ask::Choose { default, .. } | Ask::Line { default, .. } => {
            default.clone().map(Value::String)
        }
        Ask::Multi { default, .. } => Some(Value::Array(
            default.iter().cloned().map(Value::String).collect(),
        )),
        Ask::Secret { .. } => None,
        Ask::Form { fields, .. } => fields
            .iter()
            .filter(|field| !matches!(field.kind, FieldKind::Fixed { .. }))
            .filter_map(|field| {
                let default = match &field.kind {
                    FieldKind::Line { default } | FieldKind::Choose { default, .. } => {
                        default.clone().map(Value::String)
                    }
                    FieldKind::Confirm { default } => Some(Value::Bool(*default)),
                    FieldKind::Secret { .. } | FieldKind::Fixed { .. } => None,
                };
                match (default, field.optional) {
                    (Some(value), _) => Some(Some((field.id.clone(), value))),
                    (None, true) => None,
                    (None, false) => Some(None),
                }
            })
            .collect::<Option<Map<String, Value>>>()
            .map(Value::Object),
    };
    match default {
        Some(answer) => {
            eprintln!(
                "{plugin} · {} takes its default {answer} because no terminal answers",
                ask.text()
            );
            Answered::Value(answer)
        }
        None => {
            Answered::Refused("this question has no default and no terminal answers it".to_string())
        }
    }
}

fn form(prompt: &Prompt, title: &str, asked: &[Asked]) -> Result<Answered, String> {
    if !prompt.draws() {
        return Ok(Answered::Refused(
            "buildc reads a form or a secret only in a terminal that it draws".to_string(),
        ));
    }
    let rows = rows_of(asked);
    let mut fields: Vec<Field> = asked.iter().flat_map(fields_of).collect();
    let header = [common::ui::HeaderLine::Section(title.to_string())];
    let mut visited = Vec::new();
    let mut start = 0;
    loop {
        let filled = common::ui::form(
            &mut fields,
            &[crate::copy::CONTINUE, crate::copy::CANCEL],
            |fields| missing(asked, &rows, fields),
            |_| Vec::new(),
            |fields| (0..fields.len()).collect(),
            crate::copy::FORM_KEYS,
            &header,
            &[],
            start,
            &mut visited,
        )
        .map_err(|err| err.to_string())?;
        match filled {
            Filled::Took(0) => {
                return Ok(Answered::Value(Value::Object(values(
                    asked, &rows, &fields,
                ))))
            }
            Filled::Changed(at) | Filled::Opened(at) => start = at,
            Filled::Table { .. } => {}
            Filled::Took(_) | Filled::Left => return Ok(Answered::Cancelled),
        }
    }
}

fn rows_of(asked: &[Asked]) -> Vec<usize> {
    asked
        .iter()
        .enumerate()
        .flat_map(|(at, asked)| std::iter::repeat_n(at, fields_of(asked).len()))
        .collect()
}

fn fields_of(asked: &Asked) -> Vec<Field> {
    let first = field(asked);
    match asked.kind {
        FieldKind::Secret { twice: true } => {
            let again = Field::secret(&crate::copy::again(&asked.label), "").again();
            vec![first, again]
        }
        _ => vec![first],
    }
}

fn field(asked: &Asked) -> Field {
    let field = match &asked.kind {
        FieldKind::Line { default } => {
            Field::text(&asked.label, default.as_deref().unwrap_or_default())
        }
        FieldKind::Secret { .. } => Field::secret(&asked.label, ""),
        FieldKind::Fixed { value } => Field::fixed(&asked.label, value),
        FieldKind::Choose { choices, default } => {
            let at = default
                .as_deref()
                .and_then(|value| choices.iter().position(|choice| choice.value == value));
            Field::pick(&asked.label, offered(choices), at)
        }
        FieldKind::Confirm { default } => {
            let options = vec![
                Choice::new(crate::copy::YES, ""),
                Choice::new(crate::copy::NO, ""),
            ];
            Field::pick(&asked.label, options, Some(usize::from(!default)))
        }
    };
    let field = match &asked.about {
        Some(about) => field.columns(vec![common::ui::Cell::new(about)]),
        None => field,
    };
    match asked.optional {
        true => field.optional(),
        false => field,
    }
}

fn missing(asked: &[Asked], rows: &[usize], fields: &[Field]) -> Option<String> {
    rows.iter()
        .zip(fields)
        .find(|(at, field)| {
            !asked[**at].optional
                && !matches!(asked[**at].kind, FieldKind::Fixed { .. })
                && field.value().is_empty()
        })
        .map(|(at, _)| format!("{} needs a value", asked[*at].label))
}

fn values(asked: &[Asked], rows: &[usize], fields: &[Field]) -> Map<String, Value> {
    let firsts = asked
        .iter()
        .enumerate()
        .filter_map(|(at, _)| rows.iter().position(|row| *row == at));
    asked
        .iter()
        .zip(firsts.map(|row| &fields[row]))
        .filter_map(|(asked, field)| {
            let value = match (&asked.kind, &field.kind) {
                (FieldKind::Confirm { .. }, Kind::Pick { at, .. }) => Value::Bool(*at == Some(0)),
                (FieldKind::Choose { choices, .. }, Kind::Pick { at, .. }) => {
                    Value::String(choices.get((*at)?)?.value.clone())
                }
                (FieldKind::Fixed { .. }, _) => return None,
                (FieldKind::Line { .. } | FieldKind::Secret { .. }, _)
                    if field.value().is_empty() && asked.optional =>
                {
                    return None
                }
                (
                    FieldKind::Line { .. }
                    | FieldKind::Secret { .. }
                    | FieldKind::Confirm { .. }
                    | FieldKind::Choose { .. },
                    _,
                ) => Value::String(field.value()),
            };
            Some((asked.id.clone(), value))
        })
        .collect()
}

fn offered(choices: &[Offered]) -> Vec<Choice> {
    choices
        .iter()
        .map(|choice| {
            Choice::new(
                choice.label.clone(),
                choice.about.clone().unwrap_or_default(),
            )
        })
        .collect()
}

fn framed(plugin: &str, text: &str) -> String {
    format!("{plugin} · {text}")
}

fn progressed(progress: &Progress) -> String {
    let text = progress.text.as_deref().unwrap_or(&progress.progress);
    match (progress.finished, progress.done, progress.total) {
        (true, _, _) => format!("{text}: done"),
        (false, Some(done), Some(total)) => format!("{text}: {done} of {total}"),
        (false, _, _) => text.to_string(),
    }
}

enum Pull {
    Idle,
    Running {
        bar: Option<Box<common::ui::Progress>>,
        held: VecDeque<String>,
    },
}

const HELD_LINES: usize = 200;

fn relay_errors(
    errors: impl Read,
    out: &mut impl Write,
    turn: &Mutex<()>,
    plugin: &str,
    draws: bool,
) {
    let mut errors = BufReader::new(errors);
    let limit = u64::try_from(MAX_LINE).expect("the line limit fits in 64 bits");
    let mut said = Vec::new();
    let mut pull = Pull::Idle;
    let mut first = true;
    loop {
        said.clear();
        match errors.by_ref().take(limit).read_until(b'\n', &mut said) {
            Ok(0) => break,
            Ok(_) => {}
            Err(err) => {
                eprintln!("buildc stopped reading the stderr of plugin `{plugin}`: {err}");
                break;
            }
        }
        let text = String::from_utf8_lossy(&said);
        let line = cleaned(text.trim_end_matches(['\n', '\r']));
        let _turn = turn.lock();
        // Only the first stderr line can start an image pull because the launch script prints the marker before the plugin program runs. A marker on a later line is plugin output and shows as the plugin wrote it.
        let opens = std::mem::replace(&mut first, false);
        let starts = line
            .strip_prefix(crate::plugin::container::PULL_STARTS)
            .filter(|_| opens);
        pull = match (pull, starts) {
            (Pull::Idle, Some(image)) => {
                writeln!(out, "{}", crate::copy::pulling_plugin_image(plugin)).ok();
                Pull::Running {
                    bar: progress(image, draws),
                    held: VecDeque::new(),
                }
            }
            (Pull::Running { bar, .. }, _) if line == crate::plugin::container::PULL_ENDS => {
                if let Some(bar) = bar {
                    bar.close();
                }
                Pull::Idle
            }
            (
                Pull::Running {
                    bar: Some(mut bar),
                    mut held,
                },
                _,
            ) => {
                if held.len() == HELD_LINES {
                    held.pop_front();
                }
                held.push_back(line);
                match bar.advance() {
                    Ok(()) => Pull::Running {
                        bar: Some(bar),
                        held,
                    },
                    Err(_) => {
                        bar.close();
                        for line in held.drain(..) {
                            writeln!(out, "{line}").ok();
                        }
                        Pull::Running { bar: None, held }
                    }
                }
            }
            (Pull::Running { bar: None, held }, _) => {
                writeln!(out, "{line}").ok();
                Pull::Running { bar: None, held }
            }
            (Pull::Idle, None) => {
                writeln!(out, "{line}").ok();
                Pull::Idle
            }
        };
    }
    // A failed pull exits the launch script before the end marker. The held pull lines then carry the container tool's error to the user.
    if let Pull::Running { bar, held } = pull {
        if let Some(bar) = bar {
            bar.close();
        }
        let _turn = turn.lock();
        for line in held {
            writeln!(out, "{line}").ok();
        }
    }
}

fn progress(image: &str, draws: bool) -> Option<Box<common::ui::Progress>> {
    if !draws || !std::io::stdout().is_terminal() || !std::io::stderr().is_terminal() {
        return None;
    }
    let mut bar = common::ui::Progress::open("").ok()?;
    bar.step(0, 95, image).ok()?;
    Some(Box::new(bar))
}

fn cleaned(said: &str) -> String {
    let mut out = String::with_capacity(said.len());
    let mut chars = said.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => skip_escape(&mut chars),
            // A tool's progress line uses the carriage return to redraw itself.
            '\t' | '\r' => out.push(c),
            _ if buildc_plugin::message::hidden(c) => {}
            _ => out.push(c),
        }
    }
    out
}

/// The sequence shapes follow ECMA-48 and ECMA-35. A control sequence ends at a byte from "@" to "~". An operating system command ends at BEL or at ESC "\". A character set choice ends at a byte from "0" to "~".
fn skip_escape(chars: &mut std::iter::Peekable<std::str::Chars>) {
    match chars.next() {
        Some('[') => {
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    return;
                }
            }
        }
        Some(']') => {
            while let Some(c) = chars.next() {
                if c == '\u{7}' {
                    return;
                }
                if c == '\u{1b}' && chars.peek() == Some(&'\\') {
                    chars.next();
                    return;
                }
            }
        }
        Some(' '..='/') => {
            for c in chars.by_ref() {
                if ('0'..='~').contains(&c) {
                    return;
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn plugin(lines: &[&str]) -> Cursor<Vec<u8>> {
        let mut said = vec![r#"{"v":1}"#];
        said.extend_from_slice(lines);
        Cursor::new(format!("{}\n", said.join("\n")).into_bytes())
    }

    fn said(from: impl Read + Send + 'static) -> mpsc::Receiver<Said> {
        let (said_to, said) = mpsc::sync_channel(QUEUED_LINES);
        std::thread::spawn(move || read_lines(BufReader::new(from), &said_to, "disk", MAX_LINE));
        said
    }

    fn replies(lines: &[&str], prompt: &Prompt) -> (Result<Talk, String>, Vec<ToPlugin>) {
        let mut written = Vec::new();
        let talked = talk(
            &mut written,
            &said(plugin(lines)),
            "disk",
            prompt,
            &Mutex::new(()),
            || 0,
            None,
        );
        let replies = String::from_utf8(written)
            .expect("buildc writes UTF-8")
            .lines()
            .map(|line| ToPlugin::parse(line).expect("buildc writes protocol lines"))
            .collect();
        (talked, replies)
    }

    fn answer(id: &str, answer: Value) -> ToPlugin {
        ToPlugin::Answer {
            id: id.into(),
            answer,
        }
    }

    const CONFIRM: &str = r#"{"id": "go", "ask": "confirm", "text": "Go?", "yes": "Yes", "no": "No", "default": true}"#;
    const LINE: &str = r#"{"id": "name", "ask": "line", "text": "Name?"}"#;
    const SECRET: &str = r#"{"id": "pass", "ask": "secret", "text": "Password?"}"#;
    const CHOOSE: &str = r#"{"id": "type", "ask": "choose", "text": "Type?", "choices": [{"value": "qcow2", "label": "qcow2"}, {"value": "raw", "label": "raw"}]}"#;

    #[test]
    fn without_a_terminal_a_question_with_a_default_takes_its_default() {
        let (talked, replies) = replies(&[CONFIRM], &Prompt::silent());
        assert!(matches!(talked, Ok(Talk::Done { .. })));
        assert_eq!(replies, [answer("go", Value::Bool(true))]);
    }

    #[test]
    fn without_a_terminal_a_question_with_no_default_is_refused() {
        let (_, replies) = replies(&[LINE, CHOOSE, SECRET], &Prompt::silent());
        assert!(replies.iter().all(|reply| matches!(reply, ToPlugin::Refused { refused, .. } if refused.contains("no terminal"))), "{replies:?}");
        assert_eq!(replies.len(), 3);
    }

    #[test]
    fn without_a_terminal_a_form_takes_the_defaults_of_its_fields() {
        let form = r#"{"id": "account", "ask": "form", "title": "Login", "fields": [{"id": "user", "label": "User", "kind": "line", "default": "core"}, {"id": "admin", "label": "Admin", "kind": "confirm", "default": false}, {"id": "key", "label": "Key", "kind": "secret", "optional": true}]}"#;
        let (_, replies) = replies(&[form], &Prompt::silent());
        let mut filled = Map::new();
        filled.insert("user".into(), Value::String("core".into()));
        filled.insert("admin".into(), Value::Bool(false));
        assert_eq!(replies, [answer("account", Value::Object(filled))]);
    }

    #[test]
    fn a_form_with_a_required_field_and_no_default_is_refused_without_a_terminal() {
        let form = r#"{"id": "account", "ask": "form", "title": "Login", "fields": [{"id": "pass", "label": "Password", "kind": "secret"}]}"#;
        let (_, replies) = replies(&[form], &Prompt::silent());
        assert!(
            matches!(&replies[..], [ToPlugin::Refused { .. }]),
            "{replies:?}"
        );
    }

    #[test]
    fn a_scripted_answer_reaches_the_plugin_as_the_value_of_its_kind() {
        let prompt = Prompt::scripted(vec!["no".into(), "web".into(), "2".into()]);
        let (_, replies) = replies(&[CONFIRM, LINE, CHOOSE], &prompt);
        assert_eq!(
            replies,
            [
                answer("go", Value::Bool(false)),
                answer("name", Value::String("web".into())),
                answer("type", Value::String("raw".into()))
            ]
        );
    }

    #[test]
    fn a_secret_is_refused_where_buildc_draws_no_form() {
        let (_, replies) = replies(&[SECRET], &Prompt::scripted(vec!["hunter2".into()]));
        assert!(
            matches!(&replies[..], [ToPlugin::Refused { refused, .. }] if refused.contains("draws")),
            "{replies:?}"
        );
    }

    #[test]
    fn a_plugin_that_needs_a_newer_protocol_is_told_to_update_buildc() {
        let mut written = Vec::new();
        let from = said(Cursor::new(b"{\"v\":2}\n".to_vec()));
        let Err(said) = talk(
            &mut written,
            &from,
            "disk",
            &Prompt::silent(),
            &Mutex::new(()),
            || 0,
            None,
        ) else {
            panic!("buildc ran a plugin of a protocol it does not support");
        };
        assert!(
            said.contains("needs plugin protocol 2") && said.contains("update buildc"),
            "{said}"
        );
    }

    #[test]
    fn a_line_on_stdout_that_is_no_message_ends_the_call() {
        let (talked, _) = replies(&["wrote out/deb/disk.qcow2"], &Prompt::silent());
        let Err(said) = talked else {
            panic!("buildc read plain output as a protocol message");
        };
        assert!(
            said.contains("not a protocol message") && said.contains("stderr"),
            "{said}"
        );
    }

    #[test]
    fn a_refused_line_reaches_the_user_without_its_escape_sequence() {
        let (talked, _) = replies(
            &["{\"id\": \"x\", \"ask\": \"\\u001b[2Jslider\", \"text\": \"T\"}"],
            &Prompt::silent(),
        );
        let Err(said) = talked else {
            panic!("buildc read an unknown question kind");
        };
        assert!(
            said.contains("slider") && !said.contains('\u{1b}'),
            "{said:?}"
        );
    }

    #[test]
    fn a_plugin_whose_first_line_is_not_its_version_ends_the_call() {
        let mut written = Vec::new();
        let from = said(Cursor::new(b"starting\n".to_vec()));
        let Err(said) = talk(
            &mut written,
            &from,
            "disk",
            &Prompt::silent(),
            &Mutex::new(()),
            || 0,
            None,
        ) else {
            panic!("buildc took plain output as the plugin's version");
        };
        assert!(said.contains("did not start the plugin protocol"), "{said}");
    }

    #[test]
    fn a_line_past_the_limit_ends_the_call() {
        let long = format!(r#"{{"note": "{}"}}"#, "a".repeat(MAX_LINE));
        let (talked, _) = replies(&[&long], &Prompt::silent());
        assert!(matches!(talked, Err(said) if said.contains("longer than")));
    }

    #[test]
    fn a_ctrl_c_sends_one_cancel_and_the_call_ends_as_cancelled_when_the_plugin_exits() {
        let (reader, mut plugin_out) = std::io::pipe().expect("the test opens a pipe");
        writeln!(plugin_out, r#"{{"v":1}}"#).expect("the test writes to its own pipe");
        let from = said(reader);
        let open = std::cell::RefCell::new(Some(plugin_out));
        let polls = std::cell::Cell::new(0);
        let interrupts = || {
            polls.set(polls.get() + 1);
            if polls.get() > 3 {
                open.borrow_mut().take();
            }
            1
        };
        let mut written = Vec::new();
        let talked = talk(
            &mut written,
            &from,
            "disk",
            &Prompt::silent(),
            &Mutex::new(()),
            interrupts,
            None,
        );
        assert!(matches!(talked, Ok(Talk::Cancelled(_))));
        assert_eq!(
            String::from_utf8_lossy(&written),
            format!("{}\n", ToPlugin::Cancel.line())
        );
    }

    #[test]
    fn a_second_ctrl_c_returns_while_the_plugin_still_runs() {
        let (reader, mut plugin_out) = std::io::pipe().expect("the test opens a pipe");
        writeln!(plugin_out, r#"{{"v":1}}"#).expect("the test writes to its own pipe");
        let from = said(reader);
        let mut written = Vec::new();
        let talked = talk(
            &mut written,
            &from,
            "disk",
            &Prompt::silent(),
            &Mutex::new(()),
            || 2,
            None,
        );
        assert!(matches!(talked, Ok(Talk::Stopped)));
        drop(plugin_out);
    }

    #[test]
    fn a_question_after_the_cancel_is_refused() {
        let (reader, mut plugin_out) = std::io::pipe().expect("the test opens a pipe");
        writeln!(plugin_out, r#"{{"v":1}}"#).expect("the test writes to its own pipe");
        let from = said(reader);
        let open = std::cell::RefCell::new(Some(plugin_out));
        let polls = std::cell::Cell::new(0);
        let interrupts = || {
            polls.set(polls.get() + 1);
            match polls.get() {
                2 => {
                    if let Some(out) = open.borrow_mut().as_mut() {
                        writeln!(out, "{CONFIRM}").expect("the test writes to its own pipe");
                    }
                }
                6 => drop(open.borrow_mut().take()),
                _ => {}
            }
            1
        };
        let mut written = Vec::new();
        let talked = talk(
            &mut written,
            &from,
            "disk",
            &Prompt::silent(),
            &Mutex::new(()),
            interrupts,
            None,
        );
        assert!(matches!(talked, Ok(Talk::Cancelled(_))));
        let replies: Vec<ToPlugin> = String::from_utf8_lossy(&written)
            .lines()
            .map(|line| ToPlugin::parse(line).expect("buildc writes protocol lines"))
            .collect();
        assert!(
            matches!(&replies[..], [ToPlugin::Cancel, ToPlugin::Refused { refused, .. }] if refused.contains("cancelled")),
            "{replies:?}"
        );
    }

    struct Gone;

    impl Write for Gone {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
    }

    #[test]
    fn a_plugin_that_ends_before_its_refusal_still_ends_with_the_refusal() {
        let talked = talk(
            &mut Gone,
            &said(plugin(&[LINE])),
            "disk",
            &Prompt::silent(),
            &Mutex::new(()),
            || 0,
            None,
        );
        assert!(
            matches!(talked, Ok(Talk::Done { refused: Some(refused), .. }) if refused.contains("no terminal"))
        );
    }

    #[test]
    fn a_refused_question_ends_the_call_with_the_refusal() {
        let (talked, _) = replies(&[LINE], &Prompt::silent());
        assert!(
            matches!(talked, Ok(Talk::Done { refused: Some(refused), .. }) if refused.contains("no terminal"))
        );
    }

    #[test]
    fn a_choose_with_no_choice_is_refused_before_buildc_asks() {
        let empty = r#"{"id": "type", "ask": "choose", "text": "Type?", "choices": []}"#;
        let (talked, _) = replies(&[empty], &Prompt::scripted(vec!["1".into()]));
        assert!(matches!(talked, Err(said) if said.contains("no choice")));
    }

    #[test]
    fn the_stdout_reader_stops_at_the_end_of_stdout() {
        let (said_to, said) = mpsc::sync_channel(QUEUED_LINES);
        read_lines(
            Cursor::new(b"one\ntwo".to_vec()),
            &said_to,
            "disk",
            MAX_LINE,
        );
        let lines: Vec<Said> = said.try_iter().collect();
        assert_eq!(
            lines,
            [Ok(Some("one".into())), Ok(Some("two".into())), Ok(None)]
        );
    }

    #[test]
    fn a_line_exactly_at_the_limit_or_without_a_newline_is_read() {
        let full = "a".repeat(MAX_LINE);
        assert_eq!(
            line(
                &mut Cursor::new(full.clone().into_bytes()),
                "disk",
                MAX_LINE
            ),
            Ok(Some(full))
        );
        assert_eq!(
            line(&mut Cursor::new(b"last".to_vec()), "disk", MAX_LINE),
            Ok(Some("last".into()))
        );
    }

    #[test]
    fn a_wait_with_no_ctrl_c_sends_no_cancel() {
        let (reader, mut plugin_out) = std::io::pipe().expect("the test opens a pipe");
        writeln!(plugin_out, r#"{{"v":1}}"#).expect("the test writes to its own pipe");
        let from = said(reader);
        let open = std::cell::RefCell::new(Some(plugin_out));
        let polls = std::cell::Cell::new(0);
        let interrupts = || {
            polls.set(polls.get() + 1);
            if polls.get() > 3 {
                open.borrow_mut().take();
            }
            0
        };
        let mut written = Vec::new();
        let talked = talk(
            &mut written,
            &from,
            "disk",
            &Prompt::silent(),
            &Mutex::new(()),
            interrupts,
            None,
        );
        assert!(matches!(talked, Ok(Talk::Done { refused: None, .. })));
        assert!(written.is_empty(), "{}", String::from_utf8_lossy(&written));
    }

    #[test]
    fn a_ctrl_c_after_the_cancel_stops_the_call() {
        let (reader, mut plugin_out) = std::io::pipe().expect("the test opens a pipe");
        writeln!(plugin_out, r#"{{"v":1}}"#).expect("the test writes to its own pipe");
        let from = said(reader);
        let polls = std::cell::Cell::new(0);
        let interrupts = || {
            polls.set(polls.get() + 1);
            match polls.get() {
                0..=2 => 1,
                _ => 2,
            }
        };
        let mut written = Vec::new();
        let talked = talk(
            &mut written,
            &from,
            "disk",
            &Prompt::silent(),
            &Mutex::new(()),
            interrupts,
            None,
        );
        assert!(matches!(talked, Ok(Talk::Stopped)));
        assert_eq!(
            String::from_utf8_lossy(&written),
            format!("{}\n", ToPlugin::Cancel.line())
        );
        drop(plugin_out);
    }

    #[test]
    fn an_empty_answer_to_a_choose_takes_its_default() {
        let choose = r#"{"id": "type", "ask": "choose", "text": "Type?", "default": "raw", "choices": [{"value": "qcow2", "label": "qcow2"}, {"value": "raw", "label": "raw"}]}"#;
        let (_, replies) = replies(&[choose], &Prompt::scripted(vec![String::new()]));
        assert_eq!(replies, [answer("type", Value::String("raw".into()))]);
    }

    fn cancel_at(at: Instant, interrupts: usize) -> Cancel {
        Cancel { at, interrupts }
    }

    #[test]
    fn the_wait_after_a_cancel_reads_an_exit_a_ctrl_c_or_its_limit() {
        let mut done = std::process::Command::new("true")
            .spawn()
            .expect("the test starts true");
        let late = Instant::now()
            .checked_sub(AFTER_ERROR)
            .expect("the clock reaches back past the limit");
        std::thread::sleep(Duration::from_millis(200));
        let exited = waited(
            &mut done,
            "disk",
            cancel_at(late, 0),
            &|| 0,
            Some(AFTER_ERROR),
        )
        .expect("the wait reads the child");
        assert!(matches!(exited, Waited::Exited(status) if status.success()));
        let mut busy = std::process::Command::new("sleep")
            .arg("10")
            .spawn()
            .expect("the test starts sleep");
        let pressed = waited(&mut busy, "disk", cancel_at(Instant::now(), 1), &|| 2, None)
            .expect("the wait reads the child");
        let nearly = Instant::now()
            .checked_sub(AFTER_ERROR - Duration::from_millis(200))
            .expect("the clock reaches back nearly to the limit");
        let quiet = waited(
            &mut busy,
            "disk",
            cancel_at(nearly, 1),
            &|| 1,
            Some(AFTER_ERROR),
        );
        busy.kill().expect("the test ends its own sleep");
        busy.wait().expect("the test waits for its own sleep");
        assert!(matches!(pressed, Waited::Interrupted));
        assert!(
            matches!(quiet, Ok(Waited::TimedOut)),
            "the same count is no second Ctrl-C"
        );
    }

    #[test]
    fn a_plugin_that_writes_without_pause_still_takes_a_ctrl_c() {
        let mut lines = vec![r#"{"note": "copying"}"#; QUEUED_LINES * 2];
        lines.push(r#"{"note": "done"}"#);
        let (talked, replies) = replies(&lines, &Prompt::silent());
        let mut written = Vec::new();
        let interrupted = talk(
            &mut written,
            &said(plugin(&lines)),
            "disk",
            &Prompt::silent(),
            &Mutex::new(()),
            || 1,
            None,
        );
        assert!(matches!(talked, Ok(Talk::Done { .. })) && replies.is_empty());
        assert!(matches!(interrupted, Ok(Talk::Cancelled(_))));
        assert_eq!(
            String::from_utf8_lossy(&written),
            format!("{}\n", ToPlugin::Cancel.line())
        );
    }

    fn asked_field(id: &str, kind: FieldKind, optional: bool) -> Asked {
        Asked {
            id: id.into(),
            label: id.to_uppercase(),
            kind,
            about: None,
            optional,
        }
    }

    #[test]
    fn a_secret_asked_twice_takes_two_rows_and_answers_once() {
        let asked = [
            asked_field("user", FieldKind::Fixed { value: "x".into() }, false),
            asked_field("password", FieldKind::Secret { twice: true }, false),
        ];
        let rows = rows_of(&asked);
        assert_eq!(rows, [0, 1, 1]);
        let fields: Vec<Field> = asked.iter().flat_map(fields_of).collect();
        assert_eq!(fields.len(), 3);
        assert_eq!(fields[2].label, "PASSWORD again");
        let mut typed = fields;
        typed[1] = Field::secret("PASSWORD", "pw");
        typed[2] = Field::secret("PASSWORD again", "pw").again();
        let mut expected = Map::new();
        expected.insert("password".into(), Value::String("pw".into()));
        assert_eq!(values(&asked, &rows, &typed), expected);
    }

    #[test]
    fn a_form_answer_holds_each_field_as_its_kind_reads() {
        let choices = || {
            vec![
                Offered {
                    value: "qcow2".into(),
                    label: "QCOW2".into(),
                    about: None,
                },
                Offered {
                    value: "raw".into(),
                    label: "Raw".into(),
                    about: None,
                },
            ]
        };
        let line = || FieldKind::Line { default: None };
        let asked = [
            asked_field("admin", FieldKind::Confirm { default: true }, false),
            asked_field(
                "type",
                FieldKind::Choose {
                    choices: choices(),
                    default: None,
                },
                false,
            ),
            asked_field("user", line(), false),
            asked_field("note", line(), true),
        ];
        let yes_no = vec![Choice::new("Yes", ""), Choice::new("No", "")];
        let fields = [
            Field::pick("ADMIN", yes_no, Some(1)),
            Field::pick("TYPE", offered(&choices()), Some(1)),
            Field::text("USER", "core"),
            Field::text("NOTE", ""),
        ];
        let mut expected = Map::new();
        expected.insert("admin".into(), Value::Bool(false));
        expected.insert("type".into(), Value::String("raw".into()));
        expected.insert("user".into(), Value::String("core".into()));
        assert_eq!(values(&asked, &rows_of(&asked), &fields), expected);
        assert_eq!(missing(&asked, &rows_of(&asked), &fields), None);
        let required = [asked_field("user", line(), false)];
        assert_eq!(
            missing(&required, &rows_of(&required), &[Field::text("USER", "")]),
            Some("USER needs a value".into())
        );
        let optional = [asked_field("note", line(), true)];
        assert_eq!(
            missing(&optional, &rows_of(&optional), &[Field::text("NOTE", "")]),
            None
        );
        let kept = [
            asked_field("note", line(), true),
            asked_field("user", line(), false),
        ];
        let mut filled = Map::new();
        filled.insert("note".into(), Value::String("hi".into()));
        filled.insert("user".into(), Value::String(String::new()));
        assert_eq!(
            values(
                &kept,
                &rows_of(&kept),
                &[Field::text("NOTE", "hi"), Field::text("USER", "")]
            ),
            filled
        );
    }

    #[test]
    fn a_question_and_a_progress_line_carry_the_plugin_words() {
        assert_eq!(framed("disk", "Go?"), "disk · Go?");
        let progress = |done, total, finished| Progress {
            progress: "copy".into(),
            text: Some("copying".into()),
            done,
            total,
            finished,
        };
        assert_eq!(
            progressed(&progress(Some(3), Some(10), false)),
            "copying: 3 of 10"
        );
        assert_eq!(progressed(&progress(None, None, true)), "copying: done");
        assert_eq!(
            progressed(&Progress {
                progress: "copy".into(),
                text: None,
                done: None,
                total: None,
                finished: false
            }),
            "copy"
        );
    }

    #[test]
    fn a_character_set_choice_leaves_no_stray_character() {
        assert_eq!(cleaned("\u{1b}(B\u{1b}[mdone"), "done");
    }

    #[test]
    fn a_generate_hook_hears_that_no_user_answers() {
        let input = |hook| HookInput {
            hook,
            plugin: "lint".into(),
            enabled: Vec::new(),
            plan: "/plan/plan.json".into(),
        };
        let asking = Prompt::scripted(Vec::new());
        assert!(!hello(&asking, Some(input(Hook::Generate)), Map::new()).terminal);
        assert!(hello(&asking, Some(input(Hook::Check)), Map::new()).terminal);
        assert!(hello(&asking, None, Map::new()).terminal);
        assert!(!hello(&Prompt::silent(), None, Map::new()).terminal);
    }

    #[test]
    fn an_operating_system_command_ends_at_bel_even_with_a_backslash_inside() {
        assert_eq!(cleaned("\u{1b}]0;a\\b\u{7}rest"), "rest");
    }

    #[test]
    fn each_plugin_question_draws_in_buildc_widgets_under_the_plugin_name() {
        use crate::screen_tests::{assert_screen, screen};
        use common::ui::testing::{FormFrame, FormMode};
        let pick = |question: &str, options: &[Choice], on: Option<&[usize]>, at: usize| {
            screen().picker(question, options, on, "", at)
        };
        let yes_no = [Choice::new("Build with bootc", ""), Choice::new("Stop", "")];
        let drawn = assert_screen(
            "plugin-confirm",
            pick(
                &framed("disk", "Build `deb` with `bootc`?"),
                &yes_no,
                None,
                0,
            ),
        );
        assert!(
            drawn.contains("disk · Build `deb` with `bootc`?"),
            "{drawn}"
        );
        let types = || {
            vec![
                Offered {
                    value: "qcow2".into(),
                    label: "qcow2".into(),
                    about: Some("A disk for a virtual machine".into()),
                },
                Offered {
                    value: "raw".into(),
                    label: "raw".into(),
                    about: Some("A disk to write to a drive".into()),
                },
            ]
        };
        let drawn = assert_screen(
            "plugin-choose",
            pick(&framed("disk", "Disk image?"), &offered(&types()), None, 1),
        );
        assert!(drawn.contains("disk · Disk image?"), "{drawn}");
        let drawn = assert_screen(
            "plugin-multi",
            pick(
                &framed("disk", "Partitions?"),
                &offered(&types()),
                Some(&[0]),
                0,
            ),
        );
        assert!(drawn.contains("disk · Partitions?"), "{drawn}");
        let drawn = assert_screen(
            "plugin-line",
            screen().line(&framed("vm", "Account name"), "", "", Some("core")),
        );
        assert!(drawn.contains("vm · Account name"), "{drawn}");
        let asked = [
            asked_field(
                "user",
                FieldKind::Line {
                    default: Some("core".into()),
                },
                false,
            ),
            asked_field("password", FieldKind::Secret { twice: false }, false),
            asked_field("admin", FieldKind::Confirm { default: false }, true),
            asked_field(
                "type",
                FieldKind::Choose {
                    choices: types(),
                    default: Some("raw".into()),
                },
                false,
            ),
        ];
        let fields: Vec<Field> = asked.iter().map(field).collect();
        let visible: Vec<usize> = (0..fields.len()).collect();
        let header = [common::ui::HeaderLine::Section(framed("vm", "Login"))];
        let blocked = missing(&asked, &rows_of(&asked), &fields);
        let frame = FormFrame {
            fields: &fields,
            visible: &visible,
            cursor: 0,
            button: 0,
            mode: &FormMode::Rows,
            actions: &[crate::copy::CONTINUE, crate::copy::CANCEL],
            blocked: blocked.as_deref(),
            tried: false,
            keys: crate::copy::FORM_KEYS,
            header: &header,
            sections: &[],
        };
        let drawn = assert_screen("plugin-form", frame.render(&screen()));
        assert!(drawn.contains("vm · Login"), "{drawn}");
    }

    fn hooked(lines: &[&str]) -> Result<Talk, String> {
        let mut written = Vec::new();
        talk(
            &mut written,
            &said(plugin(lines)),
            "lint",
            &Prompt::silent(),
            &Mutex::new(()),
            || 0,
            Some(Hook::Check),
        )
    }

    #[test]
    fn a_hook_ends_with_its_one_answer() {
        let answered = hooked(&[
            r#"{"note": "reading the plan"}"#,
            r#"{"answer": {"findings": []}}"#,
        ]);
        assert!(
            matches!(answered, Ok(Talk::Done { answer: Some(answer), .. }) if answer["findings"].is_array())
        );
    }

    #[test]
    fn a_generate_hook_question_is_refused() {
        let mut written = Vec::new();
        let from = said(plugin(&[CONFIRM]));
        let talked = talk(
            &mut written,
            &from,
            "lint",
            &Prompt::scripted(vec!["yes".into()]),
            &Mutex::new(()),
            || 0,
            Some(Hook::Generate),
        );
        assert!(
            matches!(talked, Ok(Talk::Done { refused: Some(refused), .. }) if refused.contains("`generate` hook may not ask a question"))
        );
    }

    #[test]
    fn a_second_answer_from_a_hook_ends_the_call() {
        let answered = hooked(&[
            r#"{"answer": {"findings": []}}"#,
            r#"{"answer": {"findings": []}}"#,
        ]);
        assert!(matches!(answered, Err(said) if said.contains("second answer")));
    }

    #[test]
    fn an_answer_from_a_command_ends_the_call() {
        let (talked, _) = replies(&[r#"{"answer": {"files": []}}"#], &Prompt::silent());
        assert!(matches!(talked, Err(said) if said.contains("only a hook sends")));
    }

    #[test]
    fn a_stderr_line_that_is_not_utf8_does_not_stop_the_relay() {
        let mut errors = b"first \xff line\n".to_vec();
        errors.extend(b"second line\n");
        let mut shown = Vec::new();
        relay_errors(
            Cursor::new(errors),
            &mut shown,
            &Mutex::new(()),
            "disk",
            false,
        );
        assert_eq!(
            String::from_utf8_lossy(&shown),
            "first \u{fffd} line\nsecond line\n"
        );
    }

    #[test]
    fn a_plugin_image_pull_without_a_bar_says_one_line_and_then_the_pull_output() {
        let errors = format!(
            "{}ghcr.io/acme/qemu:3\nTrying to pull ghcr.io/acme/qemu:3...\nCopying blob sha256:aa\n{}\nplugin line\n",
            crate::plugin::container::PULL_STARTS,
            crate::plugin::container::PULL_ENDS
        );
        let mut shown = Vec::new();
        relay_errors(
            Cursor::new(errors),
            &mut shown,
            &Mutex::new(()),
            "qemu",
            false,
        );
        assert_eq!(
            String::from_utf8_lossy(&shown),
            "Plugin image `qemu` is missing. Pulling now...\nTrying to pull ghcr.io/acme/qemu:3...\nCopying blob sha256:aa\nplugin line\n"
        );
    }

    #[test]
    fn a_pull_without_a_bar_shows_its_output_and_its_error() {
        let errors = format!(
            "{}ghcr.io/acme/qemu:3\nError: unauthorized\n",
            crate::plugin::container::PULL_STARTS
        );
        let mut shown = Vec::new();
        relay_errors(
            Cursor::new(errors),
            &mut shown,
            &Mutex::new(()),
            "qemu",
            false,
        );
        assert!(String::from_utf8_lossy(&shown).ends_with("Error: unauthorized\n"));
    }

    #[test]
    fn a_pull_marker_after_the_first_line_is_plugin_output() {
        let errors = format!(
            "plugin line\n{}ghcr.io/acme/qemu:3\n",
            crate::plugin::container::PULL_STARTS
        );
        let mut shown = Vec::new();
        relay_errors(
            Cursor::new(errors),
            &mut shown,
            &Mutex::new(()),
            "qemu",
            false,
        );
        let shown = String::from_utf8_lossy(&shown);
        assert!(!shown.contains("is missing. Pulling now"), "{shown}");
        assert!(
            shown.contains(crate::plugin::container::PULL_STARTS),
            "{shown}"
        );
    }

    #[test]
    fn the_plugin_stderr_loses_its_escape_sequences_and_hidden_characters() {
        let said = "\u{1b}[31mred\u{1b}[0m \u{1b}]0;title\u{7}bell \u{1b}]8;;http://x\u{1b}\\link\tand\r\u{202e}gone\u{0}";
        assert_eq!(cleaned(said), "red bell link\tand\rgone");
    }
}
