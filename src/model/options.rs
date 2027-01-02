use crate::diag::{Issue, Issues, Source, Span};

#[derive(Clone, PartialEq)]
pub enum Value {
    String(String),
    Bool(bool),
    Integer(i128),
    Float(f64),
    Null,
}

impl Value {
    pub fn as_string(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s),
            Self::Bool(_) | Self::Integer(_) | Self::Float(_) | Self::Null => None,
        }
    }

    pub fn kdl(&self) -> String {
        match self {
            Self::String(s) => format!("{s:?}"),
            Self::Bool(b) => format!("#{b}"),
            Self::Integer(i) => i.to_string(),
            Self::Float(f) => f.to_string(),
            Self::Null => "#null".to_string(),
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            Self::String(_) | Self::Integer(_) | Self::Float(_) | Self::Null => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum OptType {
    String,
    Bool,
    List,
    Secret,
    Password,
}

impl OptType {
    pub(crate) fn parse(name: &str) -> Option<Self> {
        match name {
            "string" => Some(Self::String),
            "bool" => Some(Self::Bool),
            "list" => Some(Self::List),
            "secret" => Some(Self::Secret),
            "password" => Some(Self::Password),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub struct Opt {
    pub name: String,
    pub ty: OptType,
    pub description: String,
    pub default: Vec<Value>,
    pub choices: Vec<String>,
    pub span: Span,
    pub renovate: Option<VersionTracker>,
    pub needs: Option<String>,
    /// The option sits under this heading of the plugin manifest's `group` block.
    pub group: Option<String>,
}

#[derive(Clone)]
pub struct VersionTracker {
    pub datasource: String,
    pub dep_name: String,
    pub extract_version: Option<String>,
}

pub struct Variant {
    pub name: String,
    pub sets: Vec<(String, Vec<Value>, Span)>,
    pub span: Span,
}

#[derive(Clone, PartialEq)]
pub struct Setting {
    pub name: String,
    pub values: Vec<Value>,
    pub removes: Vec<Value>,
    pub backend_library: Option<String>,
    pub span: Span,
}

impl Setting {
    pub(crate) fn same_values(&self, other: &Self) -> bool {
        self.name == other.name && self.values == other.values && self.removes == other.removes
    }
}

#[derive(Clone)]
pub struct Change {
    pub option: String,
    pub by: String,
    pub verb: Verb,
    pub values: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Verb {
    Sets,
    Replaces,
    Appends,
    Removes,
}

impl Verb {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Sets => "sets",
            Self::Replaces => "replaces",
            Self::Appends => "appends",
            Self::Removes => "removes",
        }
    }
}

pub(crate) fn is_null(values: &[Value]) -> bool {
    matches!(values, [Value::Null])
}

pub fn env_name(option: &str) -> String {
    format!("OPT_{}", option.to_uppercase().replace('-', "_"))
}

pub(crate) fn env_value(ty: OptType, values: &[Value]) -> String {
    match ty {
        OptType::Bool => match values.first().and_then(|v| v.as_bool()) {
            Some(true) => "1".into(),
            _ => "0".into(),
        },
        OptType::String | OptType::Password => values
            .first()
            .and_then(|v| v.as_string())
            .unwrap_or_default()
            .to_string(),
        OptType::List => values
            .iter()
            .filter_map(|v| v.as_string())
            .collect::<Vec<_>>()
            .join(" "),
        // A manifest gives a secret no value to write.
        OptType::Secret => String::new(),
    }
}

pub(crate) fn check_values(
    name: &str,
    ty: OptType,
    choices: &[String],
    values: &[Value],
    src: &Source,
    span: Span,
    issues: &mut Issues,
) -> bool {
    let mut ok = true;
    let mut bad = |msg: String, help: &str| {
        issues.push(
            Issue::new(msg, src)
                .at(span, "not usable as this option's value")
                .help(help.to_string()),
        );
    };

    if is_null(values) {
        if ty == OptType::Bool {
            bad(
                format!("option `{name}` is a bool, so it takes #true or #false and never #null"),
                "declare `default #false` for an option that starts off",
            );
            return false;
        }
        return true;
    }

    match ty {
        OptType::Secret => {
            bad(
                format!("option `{name}` is a secret, so no manifest gives it a value"),
                "declare `optional=#true`. The user gives the secret in the command form or in buildc's environment under its `env=` name",
            );
            ok = false;
        }
        OptType::Bool => {
            if values.len() != 1 || values[0].as_bool().is_none() {
                bad(
                    format!("option `{name}` is a bool, so it takes one #true or #false"),
                    "bools reach the build as 1 or 0",
                );
                ok = false;
            }
        }
        OptType::String | OptType::Password => {
            if values.len() != 1 || values[0].as_string().is_none() {
                bad(
                    format!("option `{name}` is a string, so it takes exactly one"),
                    "use type=\"list\" for zero or more values",
                );
                ok = false;
            }
        }
        OptType::List => {
            for value in values {
                let Some(s) = value.as_string() else {
                    bad(
                        format!("option `{name}` is a list, so every value must be a string"),
                        "quote the value",
                    );
                    ok = false;
                    continue;
                };
                if s.chars().any(char::is_whitespace) {
                    bad(
                        format!("list value {s:?} on option `{name}` contains whitespace"),
                        "list values join on spaces to reach the build, so one containing a space would arrive as two",
                    );
                    ok = false;
                }
            }
        }
    }

    if !choices.is_empty() {
        let listed: Vec<String> = choices.iter().map(|choice| format!("`{choice}`")).collect();
        for value in values.iter().filter_map(Value::as_string) {
            if !choices.iter().any(|choice| choice == value) {
                bad(
                    format!("{value:?} is not a valid option of `{name}`"),
                    &format!("`{name}` accepts {}", crate::said(&listed)),
                );
                ok = false;
            }
        }
    }

    for value in values {
        if let Some(s) = value.as_string() {
            if s.contains(['"', '\\', '$', '`', '\n']) {
                bad(
                    format!("value {s:?} on option `{name}` contains a shell metacharacter"),
                    "option values are written into a RUN env prefix, so \" \\ $ ` and newlines are rejected",
                );
                ok = false;
            }
        }
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::Value;

    #[test]
    fn a_password_type_reads_as_its_own_type() {
        assert!(super::OptType::parse("password") == Some(super::OptType::Password));
    }

    #[test]
    fn a_value_is_written_as_kdl_spells_it() {
        assert_eq!(Value::String("44".into()).kdl(), "\"44\"");
        assert_eq!(Value::Bool(true).kdl(), "#true");
    }
}
