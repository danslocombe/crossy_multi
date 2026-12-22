// Ported from Crunda's core/src/config_manager/tests.rs; differences are marked "Road Toads:".
use super::*;
use fields_iter::FieldsInspect;

#[derive(Debug, Default, FieldsInspect)]
struct TestConfig {
    speed: f32,
    count: i32,
    small: u8,
    mask: u32,
    big: u64,
    size: usize,
    enabled: bool,
    label: String,
    names: Vec<String>,
    pos: V2,
    tint: ConfigColor,
    rect: AARectangle,
    arpeggio: crate::config_types::Adsr,
    spread: froggy_rand::FroggyGenArgs,
}

const ALL_FIELDS: &str = "\
# A comment line, ignored.
[TestConfig]
speed = 1.5   # trailing comment
count = -12
small = 200
mask = 0x1f
big = 9000000000
size = 3
enabled = true
label = hello world
names[0] = demo
names[2] = demo_aa
pos = (1.0, -2.5)
rect = (1, 2, 30, 40)
tint = lerp(WHITE, BLUE, 0.5)
arpeggio = 500 | 0 | 10000 | 50000
spread = (-1.0, 1.0) 23
";

fn new_manager() -> ConfigManager {
    let config: &'static mut TestConfig = Box::leak(Box::new(TestConfig::default()));

    ConfigManager::init(vec![ConfigRegistration { name: "TestConfig".to_owned(), data: config }])
}

fn field<'a, T: 'static>(manager: &'a ConfigManager, name: &str) -> &'a T {
    let data: &dyn FieldsInspect = &*manager.registrations[0].data;

    for i in 0..data.fields_count() {
        if data.field_name(i) == name {
            let Some(value) = data.field(i).downcast_ref::<T>() else {
                panic!("field {} is not a {}", name, std::any::type_name::<T>());
            };

            return value;
        }
    }

    panic!("no field named {}", name);
}

fn parsed_str<'a>(manager: &'a ConfigManager, file_index: usize, span: StringSpan) -> &'a str {
    span.str(&manager.files[file_index].data)
}

// Every supported field type round-trips out of the ini.
#[test]
fn parses_every_supported_field_type() {
    let mut manager = new_manager();
    manager.refresh("test.ini", ALL_FIELDS);

    assert_eq!(*field::<f32>(&manager, "speed"), 1.5);
    assert_eq!(*field::<i32>(&manager, "count"), -12);
    assert_eq!(*field::<u8>(&manager, "small"), 200);
    assert_eq!(*field::<u32>(&manager, "mask"), 0x1f);
    assert_eq!(*field::<u64>(&manager, "big"), 9_000_000_000);
    assert_eq!(*field::<usize>(&manager, "size"), 3);
    assert_eq!(*field::<bool>(&manager, "enabled"), true);
    assert_eq!(field::<String>(&manager, "label"), "hello world");
    assert_eq!(field::<Vec<String>>(&manager, "names"), &vec!["demo".to_owned(), String::new(), "demo_aa".to_owned()]);
    assert_eq!(*field::<V2>(&manager, "pos"), V2::new(1.0, -2.5));
    assert_ne!(*field::<ConfigColor>(&manager, "tint"), ConfigColor::default());
    let rect = field::<AARectangle>(&manager, "rect");
    assert_eq!((rect.x, rect.y, rect.w, rect.h), (1.0, 2.0, 30.0, 40.0));

    let arpeggio = field::<crate::config_types::Adsr>(&manager, "arpeggio");
    assert_eq!((arpeggio.attack, arpeggio.decay, arpeggio.sustain, arpeggio.release), (500.0, 0.0, 10000.0, 50000.0));

    let spread = field::<froggy_rand::FroggyGenArgs>(&manager, "spread");
    assert_eq!((spread.min, spread.max, spread.n), (-1.0, 1.0, 23));
}

// All checked-in config files use CRLF, so a stray '\r' must not hide the ']' of a section
// header or leak into a value.
#[test]
fn crlf_files_parse_like_lf_files() {
    let mut manager = new_manager();
    manager.refresh("test.ini", &ALL_FIELDS.replace('\n', "\r\n"));

    assert_eq!(manager.files.len(), 1);
    assert_eq!(manager.files[0].parsed.sections.len(), 1);
    assert_eq!(*field::<f32>(&manager, "speed"), 1.5);
    assert_eq!(field::<String>(&manager, "label"), "hello world");
    assert_eq!(*field::<i32>(&manager, "count"), -12);
}

// A '#' only comments out its own line: looking for it must never run past the line span.
#[test]
fn a_comment_only_cuts_its_own_line() {
    let ini = "[TestConfig]\nspeed = 1.5\ncount = 7 # note\nsize = 4\n";
    let mut manager = new_manager();
    manager.refresh("test.ini", ini);

    assert_eq!(*field::<f32>(&manager, "speed"), 1.5);
    assert_eq!(*field::<i32>(&manager, "count"), 7);
    assert_eq!(*field::<usize>(&manager, "size"), 4);
}

// A file with no comments at all used to walk off the end of the buffer.
#[test]
fn a_file_without_comments_parses() {
    let ini = "[TestConfig]\nspeed = 2.0\ncount = 3\nsize = 4\n";
    let mut manager = new_manager();
    manager.refresh("test.ini", ini);

    assert_eq!(*field::<f32>(&manager, "speed"), 2.0);
    assert_eq!(*field::<i32>(&manager, "count"), 3);
    assert_eq!(*field::<usize>(&manager, "size"), 4);
}

// The watcher calls refresh repeatedly; a reload replaces the file's parsed state and
// re-applies values instead of panicking or stacking duplicate entries.
#[test]
fn reloading_a_file_replaces_its_values() {
    let mut manager = new_manager();
    manager.refresh("test.ini", "[TestConfig]\nspeed = 1.0\ncount = 1\n");
    assert_eq!(*field::<f32>(&manager, "speed"), 1.0);
    assert_eq!(*field::<i32>(&manager, "count"), 1);

    manager.refresh("test.ini", "[TestConfig]\nspeed = 2.5\ncount = 2\n");
    assert_eq!(*field::<f32>(&manager, "speed"), 2.5);
    assert_eq!(*field::<i32>(&manager, "count"), 2);
    assert_eq!(manager.files.len(), 1);

    // The bytes and the spans must be replaced together, or a span resolves against the
    // previous file contents.
    let assignment = &manager.files[0].parsed.sections[0].values[0];
    assert_eq!(parsed_str(&manager, 0, assignment.value), "2.5");

    // Another name is another file, applied after the first.
    manager.refresh("other.ini", "[TestConfig]\nspeed = 3.5\n");
    assert_eq!(*field::<f32>(&manager, "speed"), 3.5);
    assert_eq!(manager.files.len(), 2);
}

// Several files may hold sections of the same struct, and unknown sections/keys are skipped.
#[test]
fn unknown_sections_and_keys_are_ignored() {
    let ini = "\
[NotRegistered]
speed = 99
[TestConfig]
speed = 4.0
not_a_field = 12
[AlsoNotRegistered]
count = 99
";
    let mut manager = new_manager();
    manager.refresh("test.ini", ini);

    assert_eq!(*field::<f32>(&manager, "speed"), 4.0);
    assert_eq!(*field::<i32>(&manager, "count"), 0);
    // Only the registered section is kept for the editor to walk.
    assert_eq!(manager.files[0].parsed.sections.len(), 1);
    assert_eq!(parsed_str(&manager, 0, manager.files[0].parsed.sections[0].name), "TestConfig");
}

// `key&variant:value = x` only applies when the variant is set to a matching value.
#[test]
fn variant_lines_apply_only_on_a_match() {
    let ini = "\
[TestConfig]
speed = 1.0
speed&level:tutorial = 2.0
speed&style:lab&level:tutorial = 3.0
";
    let mut manager = new_manager();
    manager.refresh("test.ini", ini);
    assert_eq!(*field::<f32>(&manager, "speed"), 1.0);

    manager.variants.insert("level".to_owned(), "tutorial".to_owned());
    manager.refresh("test.ini", ini);
    assert_eq!(*field::<f32>(&manager, "speed"), 2.0);

    manager.variants.insert("style".to_owned(), "lab".to_owned());
    manager.refresh("test.ini", ini);
    assert_eq!(*field::<f32>(&manager, "speed"), 3.0);

    manager.variants.insert("style".to_owned(), "other".to_owned());
    manager.refresh("test.ini", ini);
    assert_eq!(*field::<f32>(&manager, "speed"), 2.0);

    manager.variants.clear();
    manager.refresh("test.ini", ini);
    assert_eq!(*field::<f32>(&manager, "speed"), 1.0);
}

// The editor needs the raw spans back: each one must resolve to exactly the text it came from.
#[test]
fn parsed_spans_point_at_the_original_text() {
    let mut manager = new_manager();
    manager.refresh("test.ini", ALL_FIELDS);

    let config = &manager.files[0].parsed;
    assert_eq!(manager.files[0].name, "test.ini");
    assert_eq!(config.sections.len(), 1);

    let section = &config.sections[0];
    assert_eq!(parsed_str(&manager, 0, section.name), "TestConfig");
    assert_eq!(section.values.len(), 15);

    // Key spans keep the raw text (they are what the editor shows); the value span is the
    // exact text a write-back replaces.
    let speed = &section.values[0];
    assert_eq!(parsed_str(&manager, 0, speed.key), "speed");
    assert_eq!(parsed_str(&manager, 0, speed.value), "1.5");
    assert!(speed.variants.is_empty());
    assert_eq!(speed.line_number, 2);

    let arpeggio = &section.values[13];
    assert_eq!(parsed_str(&manager, 0, arpeggio.key), "arpeggio");
    assert_eq!(parsed_str(&manager, 0, arpeggio.value), "500 | 0 | 10000 | 50000");

    // Rewriting a value span is what the editor will do: bytes outside the span survive.
    let mut edited = manager.files[0].data.to_vec();
    let value = section.values[0].value;
    edited.splice(value.start as usize..value.end as usize, b"9.75".iter().copied());
    assert!(std::str::from_utf8(&edited).unwrap().contains("\nspeed = 9.75   # trailing comment\n"));
}

#[test]
fn parsed_assignment_records_variants_and_line_numbers() {
    let ini = "\
[TestConfig]
speed&level:tutorial = 2.0
";
    let mut manager = new_manager();
    manager.refresh("test.ini", ini);

    let config = &manager.files[0].parsed;
    let assignment = &config.sections[0].values[0];
    assert_eq!(parsed_str(&manager, 0, assignment.key), "speed");
    assert_eq!(parsed_str(&manager, 0, assignment.variants), "level:tutorial");
    assert_eq!(parsed_str(&manager, 0, assignment.value), "2.0");
    assert_eq!(assignment.line_number, 1);
}

#[test]
fn split_lines_handles_lf_crlf_and_missing_final_newline() {
    let data = "one\ntwo\n\nfour\n";
    let xs = split_lines(data.as_bytes());
    assert_eq!(xs.len(), 5);
    assert_eq!(xs[0].str(data.as_bytes()), "one");
    assert_eq!(xs[1].str(data.as_bytes()), "two");
    assert_eq!(xs[2].str(data.as_bytes()), "");
    assert_eq!(xs[3].str(data.as_bytes()), "four");
    assert_eq!(xs[4].str(data.as_bytes()), "");

    let data = "one\r\ntwo\r\n";
    let xs = split_lines(data.as_bytes());
    assert_eq!(xs.len(), 3);
    assert_eq!(xs[0].str(data.as_bytes()), "one");
    assert_eq!(xs[1].str(data.as_bytes()), "two");
    assert_eq!(xs[2].str(data.as_bytes()), "");

    let data = "one\ntwo";
    let xs = split_lines(data.as_bytes());
    assert_eq!(xs.len(), 2);
    assert_eq!(xs[1].str(data.as_bytes()), "two");

    assert_eq!(split_lines(b"").len(), 1);
}

#[test]
fn split_once_stays_inside_the_span() {
    let data = b"ab=cd=ef";
    let span = StringSpan::new(3, 8);

    let (before, after) = span.split_once(b'=', data).unwrap();
    assert_eq!(before.str(data), "cd");
    assert_eq!(after.str(data), "ef");

    // The '=' at index 2 is outside this span, so it must not be found.
    assert!(StringSpan::new(0, 2).split_once(b'=', data).is_none());
    // Nor may the search run past `end` and walk off the buffer.
    assert!(StringSpan::new(6, 8).split_once(b'=', data).is_none());
    assert!(span.split_once(b'#', data).is_none());
    assert!(StringSpan::default().split_once(b'#', data).is_none());
}

#[test]
fn span_trimming_clamps_to_the_span() {
    let data = b"[Test]";
    let span = StringSpan::new(0, 6);

    assert!(span.starts_with(b'[', data));
    assert!(span.ends_with(b']', data));
    assert_eq!(span.trim_start(1).trim_end(1).str(data), "Test");
    assert_eq!(span.trim_start(99), StringSpan::default());
    assert_eq!(span.trim_end(99), StringSpan::default());
    assert_eq!(StringSpan::default().len(), 0);
}


// A header with stray whitespace is still a header: otherwise its keys land on whichever
// section came before it.
#[test]
fn section_headers_tolerate_surrounding_whitespace() {
    let ini = "\
[TestConfig]   
speed = 1.0
  [TestConfig]\t
speed = 2.0
   [TestConfig]
count = 5
";
    let mut manager = new_manager();
    manager.refresh("test.ini", ini);

    assert_eq!(manager.files[0].parsed.sections.len(), 3);
    assert_eq!(*field::<f32>(&manager, "speed"), 2.0);
    assert_eq!(*field::<i32>(&manager, "count"), 5);
}

#[test]
fn field_kinds_follow_the_struct_field_types() {
    let manager = new_manager();
    assert_eq!(manager.field_kind(0, "speed"), ConfigFieldKind::F32);
    assert_eq!(manager.field_kind(0, "SPEED"), ConfigFieldKind::F32);
    assert_eq!(manager.field_kind(0, "count"), ConfigFieldKind::I32);
    assert_eq!(manager.field_kind(0, "enabled"), ConfigFieldKind::Bool);
    // Road Toads: ConfigColor is the Color kind.
    assert_eq!(manager.field_kind(0, "tint"), ConfigFieldKind::Color);
    assert_eq!(manager.field_kind(0, "names[2]"), ConfigFieldKind::StringListItem);
    assert_eq!(manager.field_kind(0, "speed[2]"), ConfigFieldKind::Unknown);
    assert_eq!(manager.field_kind(0, "not_a_field"), ConfigFieldKind::Unknown);
    assert_eq!(manager.field_kind(7, "speed"), ConfigFieldKind::Unknown);
}

#[test]
fn variants_match_needs_every_listed_variant() {
    let mut manager = new_manager();
    assert!(manager.variants_match(""));
    assert!(!manager.variants_match("style:lab"));

    manager.variants.insert("style".to_owned(), "LAB".to_owned());
    assert!(manager.variants_match("style:lab"));
    assert!(!manager.variants_match("style:lab&level:tutorial"));

    manager.variants.insert("level".to_owned(), "tutorial".to_owned());
    assert!(manager.variants_match("style:lab & level:tutorial"));
}

#[test]
fn split_key_index_strips_list_indices() {
    assert_eq!(split_key_index("texture[1]"), ("texture", Some(1)));
    assert_eq!(split_key_index("texture"), ("texture", None));
    assert_eq!(split_key_index("texture[x]"), ("texture[x]", None));
}

fn data_text(manager: &ConfigManager, file_index: usize) -> &str {
    std::str::from_utf8(&manager.files[file_index].data).unwrap()
}

fn base_text(manager: &ConfigManager, file_index: usize) -> &str {
    std::str::from_utf8(&manager.files[file_index].base).unwrap()
}

const EDIT_INI: &str = "[TestConfig]\nspeed = 1.5   # trailing comment\ntint = lerp(WHITE, BLUE, 0.5)\ncount = 3\n";

// An edit sits on top of the file: the struct and the applied text change, the base
// (what's on disk) doesn't, and only the value text is replaced.
#[test]
fn edits_apply_on_top_of_the_base_text() {
    let mut manager = new_manager();
    manager.refresh("test.ini", EDIT_INI);
    let generation = manager.generation;

    manager.set_value(0, 1, "  12.25 ").unwrap();
    manager.set_value(0, 2, "BLACK").unwrap();
    assert_eq!(*field::<f32>(&manager, "speed"), 12.25);
    assert_eq!(*field::<ConfigColor>(&manager, "tint"), ConfigColor(crate::BLACK));
    assert_ne!(manager.generation, generation);

    assert_eq!(data_text(&manager, 0), "[TestConfig]\nspeed = 12.25   # trailing comment\ntint = BLACK\ncount = 3\n");
    assert_eq!(base_text(&manager, 0), EDIT_INI);
    assert_eq!(manager.edits.len(), 2);
    assert_eq!(manager.edits[0].base_value, "1.5");
    assert_eq!(manager.base_value(0, 1), Some("1.5"));

    let values = &manager.files[0].parsed.sections[0].values;
    assert!(values[0].edited && values[1].edited && !values[2].edited);
    assert_eq!(manager.edit_for_line(0, 2), Some(1));
    assert_eq!(manager.edit_for_line(0, 3), None);
}

// A slider drag sets the same line many times: still one edit, and landing back on the
// disk value removes it.
#[test]
fn one_edit_per_assignment_and_the_disk_value_removes_it() {
    let mut manager = new_manager();
    manager.refresh("test.ini", EDIT_INI);

    manager.set_value(0, 1, "2.0").unwrap();
    manager.set_value(0, 1, "3.0").unwrap();
    assert_eq!(manager.edits.len(), 1);
    assert_eq!(manager.edits[0].value, "3.0");

    manager.set_value(0, 1, "1.5").unwrap();
    assert!(manager.edits.is_empty());
    assert_eq!(data_text(&manager, 0), EDIT_INI);
    assert!(!manager.files[0].parsed.sections[0].values[0].edited);
}

#[test]
fn values_that_would_break_the_line_are_refused() {
    let ini = "[TestConfig]\nspeed = 1.5\n";
    let mut manager = new_manager();
    manager.refresh("test.ini", ini);

    assert_eq!(manager.set_value(0, 1, "1.0 # hi"), Err(ConfigEditError::BadCharacter));
    assert_eq!(manager.set_value(0, 1, "1.0; x"), Err(ConfigEditError::BadCharacter));
    assert_eq!(manager.set_value(0, 1, "1.0\nspeed = 3"), Err(ConfigEditError::BadCharacter));
    assert_eq!(manager.set_value(0, 1, "   "), Err(ConfigEditError::Empty));
    assert_eq!(manager.set_value(0, 0, "2.0"), Err(ConfigEditError::NoSuchAssignment));
    assert_eq!(manager.set_value(3, 1, "2.0"), Err(ConfigEditError::NoSuchAssignment));

    assert!(manager.edits.is_empty());
    assert_eq!(data_text(&manager, 0), ini);
    assert_eq!(*field::<f32>(&manager, "speed"), 1.5);
}

// A value the field can't parse is refused, and the previous edit stays as it was.
#[test]
fn values_the_field_cannot_parse_are_refused() {
    let mut manager = new_manager();
    manager.refresh("test.ini", EDIT_INI);
    manager.set_value(0, 1, "2.0").unwrap();

    assert_eq!(manager.set_value(0, 1, "0.3.4"), Err(ConfigEditError::BadValue));
    assert_eq!(*field::<f32>(&manager, "speed"), 2.0);
    assert_eq!(manager.edits.len(), 1);
    assert_eq!(manager.edits[0].value, "2.0");
    assert!(!manager.files[0].parsed.sections[0].values[0].failed);

    // No previous edit: refused back to the disk value.
    assert_eq!(manager.set_value(0, 2, "notacolor"), Err(ConfigEditError::BadValue));
    assert_eq!(manager.edits.len(), 1);
    assert_ne!(*field::<ConfigColor>(&manager, "tint"), ConfigColor::default());
}

// Inactive variant lines aren't applied, so they can't be checked; they're taken as is.
#[test]
fn inactive_variant_lines_take_any_value() {
    let mut manager = new_manager();
    manager.refresh("test.ini", "[TestConfig]\nspeed = 1.0\nspeed&style:lab = 2.0\n");

    manager.set_value(0, 2, "whatever").unwrap();
    assert_eq!(*field::<f32>(&manager, "speed"), 1.0);
    assert_eq!(manager.edits[0].variants, "style:lab");
}

// The text editor saving the file under an edit: other changes come in, the edit stays.
#[test]
fn reloading_the_base_keeps_edits_on_other_lines() {
    let mut manager = new_manager();
    manager.refresh("test.ini", EDIT_INI);
    manager.set_value(0, 3, "9").unwrap();

    // Lines added above, and another value changed.
    manager.refresh("test.ini", "# new comment\n\n[TestConfig]\nspeed = 4.0   # trailing comment\ntint = lerp(WHITE, BLUE, 0.5)\ncount = 3\n");
    assert_eq!(*field::<f32>(&manager, "speed"), 4.0);
    assert_eq!(*field::<i32>(&manager, "count"), 9);
    assert_eq!(manager.edits.len(), 1);
    assert!(manager.dropped_edits.is_empty());
    assert_eq!(manager.edit_for_line(0, 5), Some(0));
    assert!(data_text(&manager, 0).ends_with("count = 9\n"));
}

// If the disk changes the edited value itself, the disk wins and the edit is reported.
#[test]
fn a_disk_change_to_the_edited_value_drops_the_edit() {
    let mut manager = new_manager();
    manager.refresh("test.ini", EDIT_INI);
    manager.set_value(0, 1, "2.0").unwrap();

    manager.refresh("test.ini", &EDIT_INI.replace("1.5", "7.0"));
    assert!(manager.edits.is_empty());
    assert_eq!(*field::<f32>(&manager, "speed"), 7.0);
    assert_eq!(manager.dropped_edits.len(), 1);
    assert_eq!(manager.dropped_edits[0].reason, DropReason::Conflict);
    assert_eq!(manager.dropped_edits[0].edit.value, "2.0");
}

#[test]
fn a_removed_line_drops_its_edit() {
    let mut manager = new_manager();
    manager.refresh("test.ini", EDIT_INI);
    manager.set_value(0, 3, "9").unwrap();

    manager.refresh("test.ini", "[TestConfig]\nspeed = 1.5\n");
    assert!(manager.edits.is_empty());
    assert_eq!(manager.dropped_edits[0].reason, DropReason::Orphan);
}

// Repeated keys are told apart by occurrence, not just by name.
#[test]
fn repeated_keys_are_separate_edits() {
    let mut manager = new_manager();
    manager.refresh("test.ini", "[TestConfig]\nspeed = 1.0\n[TestConfig]\nspeed = 2.0\n");

    manager.set_value(0, 3, "5.0").unwrap();
    assert_eq!(manager.edits[0].occurrence, 1);
    assert_eq!(*field::<f32>(&manager, "speed"), 5.0);
    assert_eq!(data_text(&manager, 0), "[TestConfig]\nspeed = 1.0\n[TestConfig]\nspeed = 5.0\n");

    manager.set_value(0, 1, "3.0").unwrap();
    assert_eq!(manager.edits.len(), 2);
    assert_eq!(manager.edits[1].occurrence, 0);
}

#[test]
fn discarding_puts_the_disk_values_back() {
    let mut manager = new_manager();
    manager.refresh("a.ini", EDIT_INI);
    manager.refresh("b.ini", "[TestConfig]\nsize = 4\n");
    manager.set_value(0, 1, "2.0").unwrap();
    manager.set_value(0, 3, "8").unwrap();
    manager.set_value(1, 1, "5").unwrap();

    manager.discard_edit(manager.edit_for_line(0, 1).unwrap());
    assert_eq!(*field::<f32>(&manager, "speed"), 1.5);
    assert_eq!(*field::<i32>(&manager, "count"), 8);
    assert_eq!(manager.edits.len(), 2);

    manager.discard_all();
    assert!(manager.edits.is_empty());
    assert_eq!(*field::<i32>(&manager, "count"), 3);
    assert_eq!(*field::<usize>(&manager, "size"), 4);
    assert_eq!(data_text(&manager, 0), EDIT_INI);
}

// Re-applying after an edit replays every file in load order, so a later file's value
// still wins over an edited line.
#[test]
fn editing_reapplies_files_in_load_order() {
    let mut manager = new_manager();
    manager.refresh("a.ini", "[TestConfig]\nspeed = 1.0\ncount = 1\n");
    manager.refresh("b.ini", "[TestConfig]\nspeed = 2.0\n");
    assert_eq!(*field::<f32>(&manager, "speed"), 2.0);

    manager.set_value(0, 1, "5.0").unwrap();
    manager.set_value(0, 2, "9").unwrap();
    assert_eq!(*field::<f32>(&manager, "speed"), 2.0);
    assert_eq!(*field::<i32>(&manager, "count"), 9);

    manager.set_value(1, 1, "3.0").unwrap();
    assert_eq!(*field::<f32>(&manager, "speed"), 3.0);
}

fn temp_ini(name: &str, text: &str) -> String {
    let dir = std::env::temp_dir().join("crunda_config_manager_tests");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    path.to_str().unwrap().to_owned()
}

// Flushing writes base + edits, which becomes the new base; the watcher's reload of our
// own write then changes nothing.
#[test]
fn flushing_writes_the_edits_and_clears_them() {
    let path = temp_ini("flush.ini", EDIT_INI);
    let mut manager = new_manager();
    manager.add_file_from_disk("flush.ini", &path);
    manager.apply_all();

    manager.set_value(0, 1, "2.0").unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), EDIT_INI);

    assert!(manager.flush_all().is_empty());
    let expected = EDIT_INI.replace("1.5", "2.0");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
    assert!(manager.edits.is_empty());
    assert_eq!(base_text(&manager, 0), expected);
    assert!(!manager.files[0].parsed.sections[0].values[0].edited);

    let generation = manager.generation;
    manager.refresh_all();
    assert_eq!(manager.generation, generation);
    assert_eq!(*field::<f32>(&manager, "speed"), 2.0);
}

// The text editor saving under an edit, through the real reload path.
#[test]
fn reloading_from_disk_keeps_edits() {
    let path = temp_ini("reload.ini", EDIT_INI);
    let mut manager = new_manager();
    manager.add_file_from_disk("reload.ini", &path);
    manager.apply_all();
    manager.set_value(0, 3, "9").unwrap();

    std::fs::write(&path, EDIT_INI.replace("1.5", "6.0")).unwrap();
    manager.refresh_all();
    assert_eq!(*field::<f32>(&manager, "speed"), 6.0);
    assert_eq!(*field::<i32>(&manager, "count"), 9);
    assert_eq!(manager.edits.len(), 1);
}

#[test]
fn bundled_files_take_edits_but_cannot_flush() {
    let mut manager = new_manager();
    manager.add_file("bundled.ini", None, EDIT_INI.as_bytes());
    manager.apply_all();
    manager.set_value(0, 1, "2.0").unwrap();

    let errors = manager.flush_all();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].0, "bundled.ini");
    assert_eq!(manager.edits.len(), 1);
    assert_eq!(*field::<f32>(&manager, "speed"), 2.0);
}

// Lines that don't apply are marked, for the editor to show.
#[test]
fn lines_that_fail_to_apply_are_marked() {
    let mut manager = new_manager();
    manager.refresh("test.ini", "[TestConfig]\nspeed = fast\nnot_a_field = 1\ncount = 2\narpeggio = 500 | 0\n");

    let values = &manager.files[0].parsed.sections[0].values;
    assert!(values[0].failed);
    assert!(values[1].failed);
    assert!(!values[2].failed);
    // A short ADSR used to index past the end of its parts.
    assert!(values[3].failed);
}
