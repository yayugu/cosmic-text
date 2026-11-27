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
