use std::path::PathBuf;

use cosmic_text::{
    fontdb, Attrs, Buffer, Fallback, Family, FontSystem, Metrics, Shaping, Weight,
};
use unicode_script::Script;

fn load_test_font(db: &mut fontdb::Database, filename: &str) {
    let repo_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let path = PathBuf::from(repo_dir).join("fonts").join(filename);
    db.load_font_data(std::fs::read(path).unwrap());
}

fn shaped_families(
    font_system: &mut FontSystem,
    text: &str,
    attrs: &Attrs<'_>,
) -> Vec<String> {
    let metrics = Metrics::new(16.0, 20.0);
    let mut buffer = Buffer::new(font_system, metrics);
    let glyph_font_ids: Vec<fontdb::ID>;
    {
        let mut buffer = buffer.borrow_with(font_system);
        buffer.set_size(Some(300.0), Some(100.0));
        buffer.set_text(text, attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(true);
        glyph_font_ids = buffer
            .layout_runs()
            .flat_map(|run| run.glyphs.iter().map(|g| g.font_id))
            .collect();
    }
    assert!(!glyph_font_ids.is_empty(), "expected at least one glyph");
    glyph_font_ids
        .into_iter()
        .map(|id| font_system.db().face(id).unwrap().families[0].0.clone())
        .collect()
}

struct TestFallback {
    script: &'static [&'static str],
    common: &'static [&'static str],
}

impl Fallback for TestFallback {
    fn common_fallback(&self) -> &[&'static str] {
        self.common
    }

    fn forbidden_fallback(&self) -> &[&'static str] {
        &[]
    }

    fn script_fallback(&self, script: Script, _locale: &str) -> &[&'static str] {
        if script == Script::Cyrillic {
            self.script
        } else {
            &[]
        }
    }
}

/// Requesting a named family at a weight it lacks must stay in that family (using its closest
/// weight) rather than jumping to an unrelated family that happens to have an exact weight match.
#[test]
fn requested_family_beats_exact_weight_in_other_family() {
    let mut db = fontdb::Database::new();
    load_test_font(&mut db, "Inter-Regular.ttf"); // static 400
    load_test_font(&mut db, "FiraMono-Medium.ttf"); // static 500

    let mut font_system = FontSystem::new_with_locale_and_db("en-US".to_string(), db);
    let attrs = Attrs::new()
        .family(Family::Name("Inter"))
        .weight(Weight::MEDIUM);

    for family in shaped_families(&mut font_system, "Hello", &attrs) {
        assert_eq!(family, "Inter");
    }
}

/// A script fallback family that lacks the exact requested weight (e.g. static 400/700 CJK sans
/// when 500/600 is requested) must still be preferred over an unrelated exact-weight font.
#[test]
fn script_fallback_beats_exact_weight_in_other_family() {
    let mut db = fontdb::Database::new();
    load_test_font(&mut db, "Inter-Regular.ttf"); // script fallback, static 400
    load_test_font(&mut db, "FiraMono-Medium.ttf"); // unrelated font, static 500

    let mut font_system = FontSystem::new_with_locale_and_db_and_fallback(
        "en-US".to_string(),
        db,
        TestFallback {
            script: &["Inter"],
            common: &[],
        },
    );
    let attrs = Attrs::new()
        .family(Family::Name("MissingPrimary"))
        .weight(Weight::MEDIUM);

    // Cyrillic goes through `script_fallback`, whereas Latin skips it.
    for family in shaped_families(&mut font_system, "Привет", &attrs) {
        assert_eq!(family, "Inter");
    }
}

/// A common fallback family that lacks the exact requested weight must still be preferred over
/// scanning arbitrary exact-weight fonts in the database.
#[test]
fn common_fallback_beats_exact_weight_in_other_family() {
    let mut db = fontdb::Database::new();
    load_test_font(&mut db, "NotoSans-Regular.ttf"); // common fallback, static 400
    load_test_font(&mut db, "FiraMono-Medium.ttf"); // unrelated font, static 500

    let mut font_system = FontSystem::new_with_locale_and_db_and_fallback(
        "en-US".to_string(),
        db,
        TestFallback {
            script: &[],
            common: &["Noto Sans"],
        },
    );
    let attrs = Attrs::new()
        .family(Family::Name("MissingPrimary"))
        .weight(Weight::MEDIUM);

    for family in shaped_families(&mut font_system, "Hello", &attrs) {
        assert_eq!(family, "Noto Sans");
    }
}

/// Requesting SemiBold (600) on a family with Medium (500) and Bold (700) must pick Bold (700)
/// per CSS Fonts Level 4 §5.2 rather than dropping down to Medium (500).
#[test]
fn semibold_prefers_heavier_weight_on_tie() {
    let repo_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let bytes = std::sync::Arc::new(
        std::fs::read(PathBuf::from(repo_dir).join("fonts").join("Inter-Regular.ttf")).unwrap(),
    );

    let mut db = fontdb::Database::new();
    for (weight, ps_name) in [(Weight::MEDIUM, "TestSans-Medium"), (Weight::BOLD, "TestSans-Bold")] {
        db.push_face_info(fontdb::FaceInfo {
            id: fontdb::ID::dummy(),
            source: fontdb::Source::Binary(bytes.clone()),
            index: 0,
            families: vec![("Test Sans".to_string(), fontdb::Language::English_UnitedStates)],
            post_script_name: ps_name.to_string(),
            style: fontdb::Style::Normal,
            weight,
            stretch: fontdb::Stretch::Normal,
            monospaced: false,
        });
    }

    let mut font_system = FontSystem::new_with_locale_and_db("en-US".to_string(), db);
    let attrs = Attrs::new()
        .family(Family::Name("Test Sans"))
        .weight(Weight::SEMIBOLD);

    let metrics = Metrics::new(16.0, 20.0);
    let mut buffer = Buffer::new(&mut font_system, metrics);
    let glyph_font_ids: Vec<fontdb::ID> = {
        let mut buffer = buffer.borrow_with(&mut font_system);
        buffer.set_size(Some(300.0), Some(100.0));
        buffer.set_text("Hello", &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(true);
        buffer
            .layout_runs()
            .flat_map(|run| run.glyphs.iter().map(|g| g.font_id))
            .collect()
    };
    assert!(!glyph_font_ids.is_empty());
    for id in glyph_font_ids {
        assert_eq!(font_system.db().face(id).unwrap().weight, Weight::BOLD);
    }
}

/// Common-script characters (e.g. CJK punctuation) that are not covered by Latin common fallbacks
/// must fall back to the `Script::Han` family before scanning arbitrary exact-weight fonts.
#[test]
fn han_fallback_is_tried_for_common_script_before_arbitrary_fonts() {
    struct HanFallback;
    impl Fallback for HanFallback {
        fn common_fallback(&self) -> &[&'static str] {
            &[]
        }
        fn forbidden_fallback(&self) -> &[&'static str] {
            &[]
        }
        fn script_fallback(&self, script: Script, _locale: &str) -> &[&'static str] {
            if script == Script::Han {
                &["Noto Sans"]
            } else {
                &[]
            }
        }
    }

    let mut db = fontdb::Database::new();
    load_test_font(&mut db, "NotoSans-Regular.ttf"); // Han fallback, static 400
    load_test_font(&mut db, "FiraMono-Medium.ttf"); // unrelated exact-weight font, static 500

    let mut font_system =
        FontSystem::new_with_locale_and_db_and_fallback("en-US".to_string(), db, HanFallback);
    let attrs = Attrs::new()
        .family(Family::Name("MissingPrimary"))
        .weight(Weight::MEDIUM);

    // Punctuation has Script::Common, so `scripts` is empty; Han fallback must still beat Fira Mono.
    for family in shaped_families(&mut font_system, "()!", &attrs) {
        assert_eq!(family, "Noto Sans");
    }
}
