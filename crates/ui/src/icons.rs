pub(crate) mod ui;

use iced::Element;
use iced::widget::{container, svg};
use mono_core::settings::FileIcons;
use mono_core::syntax::{self, Lang};

use crate::theme::{self, Look, color};

pub(crate) const FONT: &[u8] = include_bytes!("../assets/seti/seti.ttf");

const FAMILY: &str = "seti";

macro_rules! icons {
    ($($name:ident => $code:literal,
    )*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub(crate) enum Icon {
            $($name,)*
        }

        impl Icon {
            #[cfg(test)]
            const ALL: &[Icon] = &[$(Icon::$name,)*];

            pub(crate) fn glyph(self) -> char {
                let code: u32 = match self {
                    $(Icon::$name => $code,)*
                };
                char::from_u32(code).unwrap_or('?')
            }
        }
    };
}

icons! {
    File => 0xE023,
    Rust => 0xE082,
    TypeScript => 0xE099,
    React => 0xE07D,
    JavaScript => 0xE051,
    Go => 0xE039,
    Python => 0xE07B,
    Shell => 0xE089,
    Yaml => 0xE0A6,
    Config => 0xE019,
    Json => 0xE055,
    Markdown => 0xE060,
    Terraform => 0xE093,
    Jinja => 0xE053,
    Database => 0xE022,
    Docker => 0xE025,
    GitIgnore => 0xE036,
    Makefile => 0xE05F,
    License => 0xE05A,
    Lock => 0xE05D,
    Html => 0xE048,
    Css => 0xE01D,
    Sass => 0xE084,
    Xml => 0xE0A4,
    Svg => 0xE091,
    Image => 0xE04C,
    Pdf => 0xE06D,
    Zip => 0xE0A8,
    Csv => 0xE01E,
    C => 0xE00C,
    Cpp => 0xE01A,
    Java => 0xE050,
    Kotlin => 0xE058,
    Ruby => 0xE081,
    Php => 0xE070,
    Lua => 0xE05E,
    Swift => 0xE092,
    Vue => 0xE09C,
    Svelte => 0xE090,
    GraphQl => 0xE03E,
    Npm => 0xE067,
    Yarn => 0xE0A5,
    EditorConfig => 0xE026,
    TsConfig => 0xE097,
    Jenkins => 0xE052,
    PowerShell => 0xE074,
    Font => 0xE033,
    Video => 0xE09B,
    Audio => 0xE005,
    Notebook => 0xE066,
    Gitlab => 0xE038,
    Folder => 0xE032,
    Git => 0xE034,
    Search => 0xE087,
}

fn by_name(name: &str) -> Option<Icon> {
    Some(match name {
        "cargo.toml" | "cargo.lock" => Icon::Rust,
        "go.mod" | "go.sum" | "go.work" => Icon::Go,
        "package.json" | "package-lock.json" | ".npmrc" => Icon::Npm,
        "yarn.lock" | ".yarnrc" => Icon::Yarn,
        "tsconfig.json" => Icon::TsConfig,
        ".gitignore" | ".gitattributes" | ".gitmodules" | ".gitkeep" | ".dockerignore" => {
            Icon::GitIgnore
        }
        ".gitlab-ci.yml" => Icon::Gitlab,
        "makefile" | "gnumakefile" => Icon::Makefile,
        "license" | "license.md" | "license.txt" | "licence" | "licence.md" | "copying" => {
            Icon::License
        }
        ".editorconfig" => Icon::EditorConfig,
        "jenkinsfile" => Icon::Jenkins,
        "docker-compose.yml" | "docker-compose.yaml" | "compose.yml" | "compose.yaml" => {
            Icon::Docker
        }
        _ => return None,
    })
}

fn by_extension(ext: &str) -> Option<Icon> {
    Some(match ext {
        "tsx" | "jsx" => Icon::React,
        "js" | "mjs" | "cjs" => Icon::JavaScript,
        "lock" | "pem" | "crt" | "key" | "asc" | "gpg" => Icon::Lock,
        "ini" | "cfg" | "conf" | "env" | "properties" => Icon::Config,
        "html" | "htm" => Icon::Html,
        "css" => Icon::Css,
        "scss" | "sass" | "less" => Icon::Sass,
        "xml" => Icon::Xml,
        "svg" => Icon::Svg,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" => Icon::Image,
        "pdf" => Icon::Pdf,
        "zip" | "gz" | "tgz" | "tar" | "xz" | "zst" | "bz2" | "7z" => Icon::Zip,
        "csv" | "tsv" => Icon::Csv,
        "c" | "h" => Icon::C,
        "cpp" | "cc" | "cxx" | "hpp" | "hh" => Icon::Cpp,
        "java" => Icon::Java,
        "kt" | "kts" => Icon::Kotlin,
        "rb" => Icon::Ruby,
        "php" => Icon::Php,
        "lua" => Icon::Lua,
        "swift" => Icon::Swift,
        "vue" => Icon::Vue,
        "svelte" => Icon::Svelte,
        "graphql" | "gql" => Icon::GraphQl,
        "ps1" | "psm1" => Icon::PowerShell,
        "ttf" | "otf" | "woff" | "woff2" => Icon::Font,
        "mp4" | "mov" | "webm" | "mkv" => Icon::Video,
        "mp3" | "wav" | "ogg" | "flac" => Icon::Audio,
        "ipynb" => Icon::Notebook,
        _ => return None,
    })
}

pub(crate) fn for_lang(lang: Option<Lang>) -> Icon {
    match lang {
        Some(Lang::Rust) => Icon::Rust,
        Some(Lang::TypeScript) => Icon::TypeScript,
        Some(Lang::Tsx) => Icon::React,
        Some(Lang::Go) => Icon::Go,
        Some(Lang::Python) => Icon::Python,
        Some(Lang::Shell) => Icon::Shell,
        Some(Lang::Yaml) => Icon::Yaml,
        Some(Lang::Toml) => Icon::Config,
        Some(Lang::Json) => Icon::Json,
        Some(Lang::Markdown) => Icon::Markdown,
        Some(Lang::Hcl) => Icon::Terraform,
        Some(Lang::Jinja) => Icon::Jinja,
        Some(Lang::Sql) => Icon::Database,
        Some(Lang::Dockerfile) => Icon::Docker,
        None => Icon::File,
    }
}

pub(crate) fn for_file(rel: &str, first_line: Option<&str>) -> Icon {
    let name = rel.rsplit('/').next().unwrap_or(rel).to_ascii_lowercase();
    if let Some(i) = by_name(&name) {
        return i;
    }
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e)
        .filter(|_| !name.starts_with('.') || name.matches('.').count() > 1);
    if let Some(i) = ext.and_then(by_extension) {
        return i;
    }
    match syntax::detect(rel, first_line) {
        Some(lang) => for_lang(Some(lang)),
        None => Icon::File,
    }
}

pub(crate) const ICON_SCALE: f32 = 1.6;

impl Icon {
    fn material(self) -> Option<&'static [u8]> {
        Some(match self {
            Icon::File => include_bytes!("../assets/material/file.svg"),
            Icon::Rust => include_bytes!("../assets/material/rust.svg"),
            Icon::TypeScript => include_bytes!("../assets/material/typescript.svg"),
            Icon::React => include_bytes!("../assets/material/react.svg"),
            Icon::JavaScript => include_bytes!("../assets/material/javascript.svg"),
            Icon::Go => include_bytes!("../assets/material/go.svg"),
            Icon::Python => include_bytes!("../assets/material/python.svg"),
            Icon::Shell => include_bytes!("../assets/material/console.svg"),
            Icon::Yaml => include_bytes!("../assets/material/yaml.svg"),
            Icon::Config => include_bytes!("../assets/material/settings.svg"),
            Icon::Json => include_bytes!("../assets/material/json.svg"),
            Icon::Markdown => include_bytes!("../assets/material/markdown.svg"),
            Icon::Terraform => include_bytes!("../assets/material/terraform.svg"),
            Icon::Jinja => include_bytes!("../assets/material/jinja.svg"),
            Icon::Database => include_bytes!("../assets/material/database.svg"),
            Icon::Docker => include_bytes!("../assets/material/docker.svg"),
            Icon::Makefile => include_bytes!("../assets/material/makefile.svg"),
            Icon::License => include_bytes!("../assets/material/certificate.svg"),
            Icon::Lock => include_bytes!("../assets/material/lock.svg"),
            Icon::Html => include_bytes!("../assets/material/html.svg"),
            Icon::Css => include_bytes!("../assets/material/css.svg"),
            Icon::Sass => include_bytes!("../assets/material/sass.svg"),
            Icon::Xml => include_bytes!("../assets/material/xml.svg"),
            Icon::Svg => include_bytes!("../assets/material/svg.svg"),
            Icon::Image => include_bytes!("../assets/material/image.svg"),
            Icon::Pdf => include_bytes!("../assets/material/pdf.svg"),
            Icon::Zip => include_bytes!("../assets/material/zip.svg"),
            Icon::Csv => include_bytes!("../assets/material/table.svg"),
            Icon::C => include_bytes!("../assets/material/c.svg"),
            Icon::Cpp => include_bytes!("../assets/material/cpp.svg"),
            Icon::Java => include_bytes!("../assets/material/java.svg"),
            Icon::Kotlin => include_bytes!("../assets/material/kotlin.svg"),
            Icon::Ruby => include_bytes!("../assets/material/ruby.svg"),
            Icon::Php => include_bytes!("../assets/material/php.svg"),
            Icon::Lua => include_bytes!("../assets/material/lua.svg"),
            Icon::Swift => include_bytes!("../assets/material/swift.svg"),
            Icon::Vue => include_bytes!("../assets/material/vue.svg"),
            Icon::Svelte => include_bytes!("../assets/material/svelte.svg"),
            Icon::GraphQl => include_bytes!("../assets/material/graphql.svg"),
            Icon::Npm => include_bytes!("../assets/material/npm.svg"),
            Icon::Yarn => include_bytes!("../assets/material/yarn.svg"),
            Icon::EditorConfig => include_bytes!("../assets/material/editorconfig.svg"),
            Icon::TsConfig => include_bytes!("../assets/material/tsconfig.svg"),
            Icon::Jenkins => include_bytes!("../assets/material/jenkins.svg"),
            Icon::PowerShell => include_bytes!("../assets/material/powershell.svg"),
            Icon::Font => include_bytes!("../assets/material/font.svg"),
            Icon::Video => include_bytes!("../assets/material/video.svg"),
            Icon::Audio => include_bytes!("../assets/material/audio.svg"),
            Icon::Notebook => include_bytes!("../assets/material/jupyter.svg"),
            Icon::Gitlab => include_bytes!("../assets/material/gitlab.svg"),
            Icon::Folder => include_bytes!("../assets/material/folder.svg"),
            Icon::Git | Icon::GitIgnore => include_bytes!("../assets/material/git.svg"),
            Icon::Search => return None,
        })
    }
}

pub(crate) fn seti<'a>(l: Look, icon: Icon, size: f32) -> iced::widget::Text<'a> {
    l.text(icon.glyph().to_string())
        .font(iced::Font::with_name(FAMILY))
        .size(size * ICON_SCALE)
        .line_height(iced::widget::text::LineHeight::Absolute(
            line_h(size).into(),
        ))
        .color(color(theme::TEXT_MUTED))
}

fn line_h(size: f32) -> f32 {
    (size * 1.3).round()
}

const DIM: f32 = crate::theme::DIM_ALPHA;

pub(crate) fn view<'a, M: 'a>(l: Look, icon: Icon, size: f32, dim: bool) -> Element<'a, M> {
    let tone = if dim {
        theme::TEXT_FAINT
    } else {
        theme::TEXT_MUTED
    };
    let px = ui::size(Look { ui: size, ..l });
    match (l.files, icon.material()) {
        (FileIcons::Material, Some(bytes)) => container(
            svg(svg::Handle::from_memory(bytes))
                .width(px)
                .height(px)
                .opacity(if dim { DIM } else { 1.0 }),
        )
        .center_y(line_h(size))
        .into(),
        (FileIcons::Material, None) => {
            container(ui::view(ui::Ui::MagnifyingGlass, px).color(color(tone)))
                .center_y(line_h(size))
                .into()
        }
        (FileIcons::SetiGrey, _) => seti(l, icon, size).color(color(tone)).into(),
    }
}

pub(crate) fn folder<'a, M: 'a>(l: Look, open: bool, size: f32, dim: bool) -> Element<'a, M> {
    if l.files == FileIcons::SetiGrey {
        let tone = match (dim, open) {
            (true, _) => theme::TEXT_FAINT,
            (false, true) => theme::TEXT,
            (false, false) => theme::TEXT_MUTED,
        };
        return seti(l, Icon::Folder, size)
            .size(size)
            .color(color(tone))
            .into();
    }
    let bytes: &'static [u8] = if open {
        include_bytes!("../assets/material/folder-open.svg")
    } else {
        include_bytes!("../assets/material/folder.svg")
    };
    let px = ui::size(Look { ui: size, ..l });
    container(
        svg(svg::Handle::from_memory(bytes))
            .width(px)
            .height(px)
            .opacity(if dim { DIM } else { 1.0 }),
    )
    .center_y(line_h(size))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyphs(chars: &[char]) -> Vec<bool> {
        use iced::advanced::graphics::text::cosmic_text::{Font, fontdb};
        let mut db = fontdb::Database::new();
        db.load_font_data(FONT.to_vec());
        assert_eq!(db.len(), 1);
        let query = fontdb::Query {
            families: &[fontdb::Family::Name(FAMILY)],
            ..Default::default()
        };
        let id = db.query(&query).expect("the family is found by its name");
        let font = Font::new(&db, id, fontdb::Weight::NORMAL).unwrap();
        let charmap = font.as_swash().charmap();
        chars.iter().map(|c| charmap.map(*c) != 0).collect()
    }

    #[test]
    fn every_mapped_glyph_is_in_the_bundled_font() {
        let chars: Vec<char> = Icon::ALL.iter().map(|i| i.glyph()).collect();
        for (icon, has) in Icon::ALL.iter().zip(glyphs(&chars)) {
            assert!(has, "{icon:?} U+{:04X}", icon.glyph() as u32);
        }
        let unique: std::collections::HashSet<char> = chars.iter().copied().collect();
        assert_eq!(unique.len(), chars.len(), "each icon its own glyph");
        assert_eq!(glyphs(&['\u{E0FF}', 'a']), [false, false]);
    }

    #[test]
    fn names_then_extensions_then_the_language() {
        for (rel, want) in [
            ("crates/core/src/events.rs", Icon::Rust),
            ("Cargo.toml", Icon::Rust),
            ("crates/ui/Cargo.toml", Icon::Rust),
            ("pyproject.toml", Icon::Config),
            ("Dockerfile", Icon::Docker),
            ("deploy/Dockerfile.dev", Icon::Docker),
            ("docker-compose.yml", Icon::Docker),
            (".gitignore", Icon::GitIgnore),
            (".gitlab-ci.yml", Icon::Gitlab),
            ("ci/pipeline.yaml", Icon::Yaml),
            ("Makefile", Icon::Makefile),
            ("LICENSE", Icon::License),
            ("README.md", Icon::Markdown),
            ("main.tf", Icon::Terraform),
            ("templates/a.j2", Icon::Jinja),
            ("schema.sql", Icon::Database),
            ("app.tsx", Icon::React),
            ("app.ts", Icon::TypeScript),
            ("index.JS", Icon::JavaScript),
            ("logo.PNG", Icon::Image),
            ("Cargo.lock", Icon::Rust),
            ("poetry.lock", Icon::Lock),
            ("notes.txt", Icon::File),
            ("no_extension", Icon::File),
            (".env", Icon::File),
            (".env.local", Icon::File),
            ("x.env", Icon::Config),
        ] {
            assert_eq!(for_file(rel, None), want, "{rel}");
        }
    }

    #[test]
    fn a_shebang_names_the_language_of_a_file_without_an_extension() {
        assert_eq!(
            for_file("scripts/check", Some("#!/usr/bin/env bash")),
            Icon::Shell
        );
        assert_eq!(
            for_file("bin/tool", Some("#!/usr/bin/python3")),
            Icon::Python
        );
        assert_eq!(for_file("bin/tool", Some("plain")), Icon::File);
    }

    #[test]
    fn every_language_has_an_icon_of_its_own() {
        let mut seen = std::collections::HashSet::new();
        for lang in Lang::ALL {
            assert!(seen.insert(for_lang(Some(lang))), "{lang:?}");
        }
        assert_eq!(for_lang(None), Icon::File);
    }

    #[test]
    fn every_icon_but_search_has_a_material_svg() {
        for icon in Icon::ALL {
            match icon.material() {
                Some(bytes) => assert!(bytes.starts_with(b"<svg"), "{icon:?}"),
                None => assert_eq!(*icon, Icon::Search),
            }
        }
    }

    #[test]
    fn material_draws_pictures_and_search_falls_back_to_phosphor() {
        let l = Look::default();
        assert_eq!(l.files, FileIcons::Material);
        let rust: iced::Element<'_, ()> = view(l, Icon::Rust, 14.0, false);
        let mut ui = crate::testing::simulator(rust);
        assert!(ui.find("\u{E082}").is_err(), "no Seti glyph");
        let search: iced::Element<'_, ()> = view(l, Icon::Search, 14.0, true);
        let mut ui = crate::testing::simulator(search);
        assert!(ui.find(crate::testing::ph(ui::Ui::MagnifyingGlass)).is_ok());
    }

    #[test]
    fn a_folder_is_a_picture_or_the_seti_glyph() {
        let seti = Look {
            files: FileIcons::SetiGrey,
            ..Look::default()
        };
        let glyph = Icon::Folder.glyph().to_string();
        for (l, open, has) in [
            (seti, true, true),
            (seti, false, true),
            (Look::default(), true, false),
        ] {
            let el: iced::Element<'_, ()> = folder(l, open, 13.0, !open);
            let mut ui = crate::testing::simulator(el);
            assert_eq!(ui.find(glyph.as_str()).is_ok(), has, "{open}");
        }
        assert!((line_h(13.0) - 17.0).abs() < f32::EPSILON);
    }

    #[test]
    fn the_icon_draws_in_the_icon_font_and_grey() {
        let seti_grey = Look {
            files: FileIcons::SetiGrey,
            ..Look::default()
        };
        let el: iced::Element<'_, ()> = view(seti_grey, Icon::Rust, 14.0, false);
        let mut ui = crate::testing::simulator(el);
        assert!(ui.find("\u{E082}").is_ok());
    }
}
