use crate::emit::plan::{of_target, provides};
use crate::model::image::{Image, Layout, List};
use common::json::Json;

pub const LUKS_INITRAMFS: &str = "luks-initramfs";
pub const UKI_FILESYSTEM: &str = "btrfs";

#[cfg_attr(test, derive(Debug, PartialEq))]
pub(crate) struct Settled {
    pub(crate) composefs: bool,
    pub(crate) generic: bool,
    pub(crate) filesystem: String,
    pub(crate) admin: String,
}

pub fn told<'a>(
    base: Option<&'a Layout>,
    build: Option<&'a Layout>,
    pick: fn(&Layout) -> &str,
) -> Option<&'a str> {
    [build, base]
        .into_iter()
        .flatten()
        .map(pick)
        .find(|declared| !declared.is_empty())
}

fn flag(
    base: Option<&Layout>,
    build: Option<&Layout>,
    pick: fn(&Layout) -> Option<bool>,
) -> Option<bool> {
    [build, base].into_iter().flatten().find_map(pick)
}

pub(crate) fn settle(
    base: Option<&Layout>,
    build: Option<&Layout>,
    uki: bool,
) -> Option<(Settled, String)> {
    let told = |pick: fn(&Layout) -> &str| told(base, build, pick).map(str::to_string);
    let flag = |pick: fn(&Layout) -> Option<bool>| flag(base, build, pick);
    let bootloader = if uki {
        "systemd".into()
    } else {
        told(|l| &l.bootloader)?
    };
    let settled = Settled {
        composefs: uki || flag(|l| l.composefs)?,
        generic: uki || flag(|l| l.generic)?,
        filesystem: if uki {
            UKI_FILESYSTEM.into()
        } else {
            told(|l| &l.filesystem)?
        },
        admin: told(|l| &l.admin_group)?,
    };
    Some((settled, bootloader))
}

pub(crate) fn luks_initramfs(image: &Image) -> bool {
    crate::emit::plan::provides(
        image,
        &image.entries.iter().collect::<Vec<_>>(),
        LUKS_INITRAMFS,
    )
}

pub(crate) fn answers(image: &Image) -> Option<(Settled, String)> {
    settle(
        image.base_install(),
        image.layout.as_ref(),
        image.seals_uki(),
    )
}

pub fn unanswered(base: Option<&Layout>, build: Option<&Layout>, uki: bool) -> Vec<&'static str> {
    if settle(base, build, uki).is_some() {
        return Vec::new();
    }
    let told = |pick: fn(&Layout) -> &str| told(base, build, pick).is_some();
    let flag = |pick: fn(&Layout) -> Option<bool>| flag(base, build, pick).is_some();
    [
        ("filesystem", told(|l| &l.filesystem) || uki),
        ("composefs", flag(|l| l.composefs) || uki),
        ("generic-image", flag(|l| l.generic) || uki),
        ("admin-group", told(|l| &l.admin_group)),
        ("bootloader", told(|l| &l.bootloader) || uki),
    ]
    .into_iter()
    .filter(|(_, declared)| !declared)
    .map(|(name, _)| name)
    .collect()
}

pub fn refusal(list: &List, name: &str) -> String {
    let declared = list
        .targets()
        .into_iter()
        .find(|t| t.to_string() == name)
        .and_then(|t| list.images.iter().find(|i| i.id == t.image));
    let Some(image) = declared else {
        return format!("`{name}` is not a target here");
    };
    if image.base.is_none() {
        return format!("`{name}` declares no base, so there is nothing to install");
    }
    format!(
        "`{name}` answers no {}, and guessing one erases a disk before it fails to \
         boot\n\nhelp: declare each in the build's `install {{ }}` block in buildc.kdl. The base \
         component's `base` block can answer each one except the bootloader. The build picks \
         the bootloader from those the base component lists",
        unanswered(
            image.base_install(),
            image.layout.as_ref(),
            image.seals_uki()
        )
        .join(", ")
    )
}

pub fn seals(base: Option<&Layout>, build: Option<&Layout>, uki: bool) -> bool {
    uki || flag(base, build, |declared| declared.composefs).unwrap_or(false)
}

pub fn build(list: &List, name: &str, image: &str, imgref: &str) -> Option<Json> {
    let published = list
        .targets()
        .into_iter()
        .find(|target| target.to_string() == name)?
        .published();
    let (declared, entries) = of_target(list, name)?;
    let layout = declared.layout.as_ref();
    declared.base.as_ref()?;
    let (settled, bootloader) = settle(declared.base_install(), layout, declared.seals_uki())?;

    let mut fields = vec![
        ("image", Json::string(image)),
        ("targetImgref", Json::string(imgref)),
        ("composeFsBackend", Json::Bool(settled.composefs)),
        ("genericImage", Json::Bool(settled.generic)),
        ("bootloader", Json::string(&bootloader)),
        ("filesystem", Json::string(&settled.filesystem)),
        ("hostname", Json::string(published)),
        (
            "user",
            Json::object([("groups", Json::strings([&settled.admin]))]),
        ),
    ];
    if provides(declared, &entries, LUKS_INITRAMFS) {
        fields.push(("luksInitramfs", Json::Bool(true)));
    }
    Some(Json::object(fields))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn fixture(name: &str) -> List {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/repos")
            .join(name);
        let (list, issues) = List::load(&root);
        assert!(issues.is_empty(), "{name} is a clean fixture");
        list
    }

    #[test]
    fn the_base_settles_the_boot_chain_and_nothing_else_does() {
        let deb = fixture("deb-families");
        let recipe = build(
            &deb,
            "forky",
            "localhost/forky:latest",
            "ghcr.io/someone/forky:latest",
        )
        .expect("a debian target has an answer");
        assert_eq!(
            recipe.render(),
            "{\n  \"image\": \"localhost/forky:latest\",\n  \"targetImgref\": \
             \"ghcr.io/someone/forky:latest\",\n  \"composeFsBackend\": true,\n  \
             \"genericImage\": true,\n  \"bootloader\": \"grub2\",\n  \
             \"filesystem\": \"ext4\",\n  \"hostname\": \"forky\",\n  \"user\": \
             {\n    \"groups\": [\n      \"sudo\"\n    ]\n  }\n}\n"
        );

        let field = |list: &List, name: &str, key: &str| match build(list, name, "image", "imgref")
        {
            Some(Json::Object(fields)) => fields
                .iter()
                .find(|(had, _)| had == key)
                .map(|(_, value)| value.render().trim().to_string()),
            _ => None,
        };
        assert_eq!(
            field(&deb, "ubuntu", "bootloader").as_deref(),
            Some("\"grub2\"")
        );
        assert_eq!(field(&deb, "ubuntu", "user"), field(&deb, "forky", "user"));

        let fedora = fixture("minimal");
        let target = fedora.default_target().expect("the fixture publishes one");
        let target = target.to_string();
        assert_eq!(
            field(&fedora, &target, "composeFsBackend").as_deref(),
            Some("false")
        );
        assert_eq!(
            field(&fedora, &target, "genericImage").as_deref(),
            Some("false")
        );
        assert_eq!(
            field(&fedora, &target, "filesystem").as_deref(),
            Some("\"xfs\"")
        );
        assert_eq!(
            field(&fedora, &target, "user").as_deref(),
            Some("{\n  \"groups\": [\n    \"wheel\"\n  ]\n}")
        );
    }

    #[test]
    fn a_declared_layout_replaces_the_base_filesystem() {
        let deb = fixture("deb-families");
        let recipe = build(&deb, "debian", "image", "imgref").expect("a debian target");
        let field = |key: &str| match &recipe {
            Json::Object(fields) => fields
                .iter()
                .find(|(had, _)| had == key)
                .map(|(_, value)| value.render().trim().to_string()),
            _ => None,
        };
        assert_eq!(field("filesystem").as_deref(), Some("\"btrfs\""));
        assert_eq!(field("bootloader").as_deref(), Some("\"systemd\""));
        assert_eq!(field("composeFsBackend").as_deref(), Some("true"));

        let plain = build(&deb, "forky", "image", "imgref").expect("a debian target");
        let Json::Object(fields) = plain else {
            panic!("a recipe is an object")
        };
        assert!(fields
            .iter()
            .any(|(had, value)| had == "bootloader" && value.render().trim() == "\"grub2\""));
    }

    #[test]
    fn the_build_s_composefs_answer_replaces_the_base_s() {
        let sealing = layout(Some(true));
        let plain = layout(Some(false));
        assert!(!seals(None, None, false));
        assert!(seals(Some(&sealing), None, false));
        assert!(!seals(Some(&sealing), Some(&plain), false));
        assert!(
            seals(Some(&plain), Some(&sealing), false),
            "in both directions"
        );
        assert!(seals(None, None, true));
    }

    fn layout(composefs: Option<bool>) -> crate::model::image::Layout {
        crate::model::image::Layout {
            filesystem: String::new(),
            bootloader: String::new(),
            composefs,
            generic: None,
            admin_group: String::new(),
            span: crate::diag::Span::default(),
            src: crate::diag::Source::new("buildc.kdl", ""),
        }
    }

    fn base_answers() -> crate::model::image::Layout {
        let mut answers = layout(Some(false));
        answers.filesystem = "xfs".into();
        answers.generic = Some(false);
        answers.admin_group = "wheel".into();
        answers
    }

    #[test]
    fn the_bootloader_is_the_build_s_own_answer() {
        let base = base_answers();
        assert_eq!(unanswered(Some(&base), None, false), ["bootloader"]);
        assert_eq!(settle(Some(&base), None, false), None);
        let deb = fixture("deb-families");
        assert!(build(&deb, "ubuntu", "image", "imgref").is_some());

        let silent = fixture("multi-image");
        let name = silent.default_target().expect("a target").to_string();
        assert!(build(&silent, &name, "image", "imgref").is_none());
        assert!(refusal(&silent, &name).contains("answers no bootloader"));
    }

    #[test]
    fn a_build_on_a_silent_base_answers_in_full_or_not_at_all() {
        assert_eq!(
            unanswered(None, None, false),
            [
                "filesystem",
                "composefs",
                "generic-image",
                "admin-group",
                "bootloader"
            ]
        );

        let mut half = layout(Some(true));
        half.filesystem = "btrfs".into();
        assert_eq!(
            unanswered(None, Some(&half), false),
            ["generic-image", "admin-group", "bootloader"]
        );
        assert_eq!(
            unanswered(Some(&base_answers()), Some(&half), false),
            ["bootloader"]
        );
        assert_eq!(unanswered(None, None, true), ["admin-group"]);

        let mut whole = half;
        whole.generic = Some(true);
        whole.admin_group = "sudo".into();
        whole.bootloader = "systemd".into();
        assert_eq!(unanswered(None, Some(&whole), false), Vec::<&str>::new());
        let (settled, bootloader) =
            settle(Some(&base_answers()), Some(&whole), false).expect("all five are declared");
        assert_eq!(bootloader, "systemd");
        assert_eq!(settled.filesystem, "btrfs");
        assert_eq!(settled.admin, "sudo");
        assert!(settled.composefs && settled.generic);
    }

    #[test]
    fn an_image_on_a_silent_base_installs_off_its_own_declaration() {
        let arch = fixture("unmeasured-family");
        let recipe =
            build(&arch, "arch", "localhost/arch:latest", "imgref").expect("all five are declared");
        assert_eq!(
            recipe.render(),
            "{\n  \"image\": \"localhost/arch:latest\",\n  \"targetImgref\": \"imgref\",\n  \
             \"composeFsBackend\": true,\n  \"genericImage\": true,\n  \"bootloader\": \
             \"systemd\",\n  \"filesystem\": \"btrfs\",\n  \"hostname\": \"arch\",\n  \
             \"user\": {\n    \"groups\": [\n      \"wheel\"\n    ]\n  }\n}\n"
        );
    }

    #[test]
    fn a_build_without_answers_is_refused_rather_than_defaulted() {
        assert!(settle(None, None, false).is_none());
        let mut half = layout(Some(true));
        half.filesystem = "btrfs".into();
        assert!(settle(None, Some(&half), false).is_none());
        let deb = fixture("deb-families");
        assert!(build(&deb, "not-a-target", "image", "imgref").is_none());
    }

    #[test]
    fn a_uki_chain_sets_systemd_boot_without_a_layout_answer() {
        let base = base_answers();
        let (settled, bootloader) = settle(Some(&base), None, true).expect("the base answers");
        assert_eq!(bootloader, "systemd");
        assert!(settled.composefs);
        assert!(settled.generic);
        assert_eq!(settled.filesystem, "btrfs");
        assert_eq!(unanswered(Some(&base), None, true), Vec::<&str>::new());

        let list = crate::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/repos/uki")).list;
        let recipe = build(&list, "shim", "image", "imgref")
            .expect("an installable UKI image")
            .render();
        assert!(recipe.contains("\"bootloader\": \"systemd\""), "{recipe}");
        assert!(!recipe.contains("\"boot\""), "{recipe}");
        assert!(recipe.contains("\"luksInitramfs\": true"), "{recipe}");
    }
}
