// Ported from Crunda's core/src/config_manager.rs. Keep it close to that file so later changes port across;
// differences are marked "Road Toads:".

use std::any::Any;
use std::collections::BTreeMap;

use fields_iter::FieldsInspect;
// Road Toads: the rest of Crunda's primitives lives in config_types; err! is a crate macro.
use crossy_multi_core::math::{AARectangle, V2};
use crate::config_types::{ConfigColor, V3};

// Road Toads: ConfigRegistration is core's (core/src/config.rs, as Crunda's core has it), so core can register its
// own configs.
pub use crossy_multi_core::config::ConfigRegistration;

/// One ini file. `base` is the text on disk (or bundled into publish builds); `data` is
/// the base with the in-game `ConfigEdit`s spliced into it, and is what gets applied.
/// Edits only change values, so `base_parsed` and `parsed` always have the same
/// sections, assignments and line numbers; only the value spans differ.
pub struct ConfigFile {
    /// Display name, e.g. `style.ini`.
    pub name: String,
    /// Where the file is reloaded from and flushed to. None for bundled configs.
    pub path: Option<String>,
    pub base: Box<[u8]>,
    pub base_parsed: ParsedConfig,
    pub data: Box<[u8]>,
    pub parsed: ParsedConfig,
}

/// An in-game change to one assignment's value, kept on top of the file until it is
/// flushed or discarded. Text edits made outside the game reload `base` underneath it.
///
/// The assignment is named by section, key, variant suffix and occurrence rather than by
/// line, so it survives lines being added or moved in a text editor.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigEdit {
    pub file: usize,
    pub section: String,
    pub key: String,
    pub variants: String,
    /// Index among the file's assignments with this section, key and variants.
    pub occurrence: u32,
    /// The value on disk when the edit was made. If the disk value changes under the
    /// edit, the disk wins and the edit is dropped (see `dropped_edits`).
    pub base_value: String,
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropReason {
    /// The value changed on disk.
    Conflict,
    /// The assignment is no longer in the file.
    Orphan,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DroppedEdit {
    pub edit: ConfigEdit,
    pub reason: DropReason,
}

pub struct ConfigManager {
    pub registrations: Vec<ConfigRegistration>,
    pub variants: BTreeMap<String, String>,

    /// Every config file, in load order (which is also the order values are applied).
    pub files: Vec<ConfigFile>,
    /// At most one edit per assignment.
    pub edits: Vec<ConfigEdit>,
    /// Edits dropped by reloads, for the editor to report. Whoever reports them clears this.
    pub dropped_edits: Vec<DroppedEdit>,

    /// Bumped whenever any file's text changes (load, reload or edit), so editor views
    /// can rebuild cached rows only when needed.
    pub generation: u32,
}

/// The type of the struct field an assignment writes, for picking an editor widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigFieldKind {
    Unknown,
    F32,
    I32,
    U8,
    U32,
    U64,
    Usize,
    Bool,
    String,
    StringListItem,
    // Road Toads: ConfigColor; there is no separate OpaqueColor.
    Color,
    V2,
    V3,
    AARectangle,
    Adsr,
    FroggyGenArgs,
}

/// `texture[1]` -> (`texture`, Some(1)); anything else is returned as is.
pub fn split_key_index(key: &str) -> (&str, Option<usize>) {
    if let Some(index_open_idx) = key.find('[')
        && let Some(index_end_idx) = key.find(']')
        && index_open_idx < index_end_idx
        && let Ok(parsed_index) = key[index_open_idx + 1..index_end_idx].parse::<usize>() {
        return (&key[0..index_open_idx], Some(parsed_index));
    }

    (key, None)
}

/// Why an edit was refused. Nothing is changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigEditError {
    NoSuchAssignment,
    /// `#`, `;` and line breaks would end or comment out the value.
    BadCharacter,
    Empty,
    /// The field's type can't be parsed from the value.
    BadValue,
}

/// True when every `k:v` in a `&`-joined variant list (the text after a key's first `&`)
/// is set in `variants`. An empty list always matches.
pub fn variants_match(variants: &BTreeMap<String, String>, list: &str) -> bool {
    if list.trim().is_empty() {
        return true;
    }

    for variant_split in list.split('&') {
        let (k, v) = variant_split.split_once(':').unwrap_or((variant_split, "true"));
        match variants.get(k.trim()) {
            Some(got) if got.eq_ignore_ascii_case(v.trim()) => {},
            _ => return false,
        }
    }

    true
}

impl ConfigManager {
    pub fn init(registrations: Vec<ConfigRegistration>) -> Self {
        Self {
            registrations,
            variants: Default::default(),
            files: Vec::new(),
            edits: Vec::new(),
            dropped_edits: Vec::new(),
            generation: 0,
        }
    }

    /// Add a file in load order. Values are not applied until `apply_all`/`refresh_all`.
    pub fn add_file(&mut self, name: &str, path: Option<String>, text: &[u8]) -> usize {
        let text = match std::str::from_utf8(text) {
            Ok(_) => text,
            Err(_) => {
                err!("[Config] {} is not valid utf8, does it have a bad char?", name);
                &[]
            }
        };

        let base_parsed = parse_config(&self.registrations, text);
        self.files.push(ConfigFile {
            name: name.to_owned(),
            path,
            base: text.into(),
            data: text.into(),
            parsed: base_parsed.clone(),
            base_parsed,
        });
        self.generation = self.generation.wrapping_add(1);
        self.files.len() - 1
    }

    /// Add a file read from `path`. A missing file is logged and added empty, so a
    /// later reload can still pick it up.
    pub fn add_file_from_disk(&mut self, name: &str, path: &str) -> usize {
        let text = match std::fs::read(path) {
            Ok(text) => text,
            Err(_) => {
                err!("[Config] Failed to open {}", path);
                Vec::new()
            }
        };
        self.add_file(name, Some(path.to_owned()), &text)
    }

    /// Re-read files from disk (dev builds) and re-apply every value. Also how variant
    /// changes take effect.
    pub fn refresh_all(&mut self) {
        self.reload_from_disk();
        self.apply_all();
    }

    /// Re-read every file that has a path. A file whose text changed gets a new base and
    /// its edits are re-resolved on top (dropping ones the change conflicts with). Our
    /// own flushes come back unchanged and cost nothing.
    pub fn reload_from_disk(&mut self) {
        for i in 0..self.files.len() {
            let Some(path) = &self.files[i].path else {
                continue;
            };

            let Ok(text) = std::fs::read(path) else {
                err!("[Config] Failed to open {}", path);
                continue;
            };

            if *text == *self.files[i].base {
                continue;
            }

            if std::str::from_utf8(&text).is_err() {
                err!("[Config] {} is not valid utf8, does it have a bad char?", path);
                continue;
            }

            self.set_base(i, &text);
        }
    }

    /// Replace a file's base text (adding the file if it isn't loaded yet) and re-apply
    /// everything: what a reload does, without the disk.
    pub fn refresh(&mut self, name: &str, text: &str) {
        let mut index = None;
        for (i, file) in self.files.iter().enumerate() {
            if file.name == name {
                index = Some(i);
                break;
            }
        }

        match index {
            Some(i) => self.set_base(i, text.as_bytes()),
            None => {
                self.add_file(name, None, text.as_bytes());
            }
        }

        self.apply_all();
    }

    fn set_base(&mut self, file_index: usize, text: &[u8]) {
        let file = &mut self.files[file_index];
        file.base = text.into();
        file.base_parsed = parse_config(&self.registrations, text);
        self.rebuild_file(file_index);
    }

    /// Recompute a file's `data` from its base and edits. Edits whose assignment is gone,
    /// or whose disk value changed, are dropped.
    fn rebuild_file(&mut self, file_index: usize) {
        let ConfigManager { registrations, files, edits, dropped_edits, .. } = self;
        let file = &mut files[file_index];

        let mut splices: Vec<Splice> = Vec::new();
        let mut i = 0;
        while i < edits.len() {
            let edit = &edits[i];
            if edit.file != file_index {
                i += 1;
                continue;
            }

            let found = find_by_identity(&file.base_parsed, &file.base, &edit.section, &edit.key, &edit.variants, edit.occurrence);
            let Some((section_index, value_index)) = found else {
                dropped_edits.push(DroppedEdit { edit: edits.remove(i), reason: DropReason::Orphan });
                continue;
            };

            let span = file.base_parsed.sections[section_index].values[value_index].value;
            if span.str(&file.base) != edit.base_value {
                dropped_edits.push(DroppedEdit { edit: edits.remove(i), reason: DropReason::Conflict });
                continue;
            }

            splices.push(Splice { span, section_index, value_index, edit_index: i });
            i += 1;
        }

        splices.sort_by_key(splice_start);

        let mut data = Vec::with_capacity(file.base.len());
        let mut cursor = 0;
        for splice in &splices {
            data.extend_from_slice(&file.base[cursor..splice.span.start as usize]);
            data.extend_from_slice(edits[splice.edit_index].value.as_bytes());
            cursor = splice.span.end as usize;
        }
        data.extend_from_slice(&file.base[cursor..]);

        file.parsed = parse_config(registrations, &data);
        file.data = data.into_boxed_slice();
        for splice in &splices {
            file.parsed.sections[splice.section_index].values[splice.value_index].edited = true;
        }

        self.generation = self.generation.wrapping_add(1);
    }

    /// Apply every file's current values to the registered structs, in load order, and
    /// record which assignments failed to apply.
    pub fn apply_all(&mut self) {
        let ConfigManager { registrations, variants, files, .. } = self;
        for file in files.iter_mut() {
            apply_file(registrations, variants, file);
        }

        // Road Toads: values that parse but would break something are checked after every apply.
        crate::config::check_values();
    }

    /// True when every `k:v` in a `&`-joined variant list is currently set.
    pub fn variants_match(&self, list: &str) -> bool {
        variants_match(&self.variants, list)
    }

    /// The type of the field `key` (which may carry a `[n]` index) sets in a registered config.
    pub fn field_kind(&self, registered_config_id: i32, key: &str) -> ConfigFieldKind {
        let Some(registration) = self.registrations.get(registered_config_id as usize) else {
            return ConfigFieldKind::Unknown;
        };

        let (key, key_index) = split_key_index(key.trim());
        for i in 0..registration.data.fields_count() {
            if !registration.data.field_name(i).eq_ignore_ascii_case(key) {
                continue;
            }

            let field = registration.data.field(i);
            if key_index.is_some() {
                if field.is::<Vec<String>>() {
                    return ConfigFieldKind::StringListItem;
                }
                return ConfigFieldKind::Unknown;
            }

            if field.is::<f32>() { return ConfigFieldKind::F32; }
            if field.is::<i32>() { return ConfigFieldKind::I32; }
            if field.is::<u8>() { return ConfigFieldKind::U8; }
            if field.is::<u32>() { return ConfigFieldKind::U32; }
            if field.is::<u64>() { return ConfigFieldKind::U64; }
            if field.is::<usize>() { return ConfigFieldKind::Usize; }
            if field.is::<bool>() { return ConfigFieldKind::Bool; }
            if field.is::<String>() { return ConfigFieldKind::String; }
            if field.is::<ConfigColor>() { return ConfigFieldKind::Color; }
            if field.is::<V2>() { return ConfigFieldKind::V2; }
            if field.is::<V3>() { return ConfigFieldKind::V3; }
            if field.is::<AARectangle>() { return ConfigFieldKind::AARectangle; }
            if field.is::<crate::config_types::Adsr>() { return ConfigFieldKind::Adsr; }
            if field.is::<froggy_rand::FroggyGenArgs>() { return ConfigFieldKind::FroggyGenArgs; }
            return ConfigFieldKind::Unknown;
        }

        ConfigFieldKind::Unknown
    }

    /// (section index, value index) of the assignment on `line_number` of a file. Base and
    /// current text share line numbers, so this indexes either parse.
    pub fn find_assignment(&self, file_index: usize, line_number: i32) -> Option<(usize, usize)> {
        let file = self.files.get(file_index)?;
        for (section_index, section) in file.parsed.sections.iter().enumerate() {
            for (value_index, assignment) in section.values.iter().enumerate() {
                if assignment.line_number == line_number {
                    return Some((section_index, value_index));
                }
            }
        }
        None
    }

    /// Index into `edits` of the edit for the assignment on `line_number`, if any.
    pub fn edit_for_line(&self, file_index: usize, line_number: i32) -> Option<usize> {
        let (section_index, value_index) = self.find_assignment(file_index, line_number)?;
        let file = &self.files[file_index];
        let assignment = &file.base_parsed.sections[section_index].values[value_index];
        let section = file.base_parsed.sections[section_index].name.str(&file.base);
        let key = assignment.key.str(&file.base);
        let variants = assignment.variants.str(&file.base);
        let occurrence = occurrence_of(&file.base_parsed, &file.base, section_index, value_index);
        self.edit_index(file_index, section, key, variants, occurrence)
    }

    fn edit_index(&self, file_index: usize, section: &str, key: &str, variants: &str, occurrence: u32) -> Option<usize> {
        for (i, edit) in self.edits.iter().enumerate() {
            if edit.file == file_index
                && edit.occurrence == occurrence
                && edit.section == section
                && edit.key == key
                && edit.variants == variants {
                return Some(i);
            }
        }
        None
    }

    /// The disk value of the assignment on `line_number`, whether or not it is edited.
    pub fn base_value(&self, file_index: usize, line_number: i32) -> Option<&str> {
        let (section_index, value_index) = self.find_assignment(file_index, line_number)?;
        let file = &self.files[file_index];
        Some(file.base_parsed.sections[section_index].values[value_index].value.str(&file.base))
    }

    /// Set an assignment's value as an edit on top of the file and re-apply everything.
    /// Setting it back to the disk value removes the edit. A value the field can't parse
    /// is refused and nothing changes (checked only while the line is active, since that
    /// is when it gets applied).
    pub fn set_value(&mut self, file_index: usize, line_number: i32, value: &str) -> Result<(), ConfigEditError> {
        let value = value.trim();
        if value.is_empty() {
            return Err(ConfigEditError::Empty);
        }

        for c in value.bytes() {
            if c == b'#' || c == b';' || c == b'\n' || c == b'\r' {
                return Err(ConfigEditError::BadCharacter);
            }
        }

        let Some((section_index, value_index)) = self.find_assignment(file_index, line_number) else {
            return Err(ConfigEditError::NoSuchAssignment);
        };

        let file = &self.files[file_index];
        let assignment = file.base_parsed.sections[section_index].values[value_index];
        let section = file.base_parsed.sections[section_index].name.str(&file.base).to_owned();
        let key = assignment.key.str(&file.base).to_owned();
        let variants = assignment.variants.str(&file.base).to_owned();
        let base_value = assignment.value.str(&file.base).to_owned();
        let occurrence = occurrence_of(&file.base_parsed, &file.base, section_index, value_index);

        let mut previous_value = None;
        if let Some(i) = self.edit_index(file_index, &section, &key, &variants, occurrence) {
            previous_value = Some(self.edits.remove(i).value);
        }

        if value != base_value {
            self.edits.push(ConfigEdit {
                file: file_index,
                section: section.clone(),
                key: key.clone(),
                variants: variants.clone(),
                occurrence,
                base_value: base_value.clone(),
                value: value.to_owned(),
            });
        }

        self.rebuild_file(file_index);
        self.apply_all();

        let failed = self.files[file_index].parsed.sections[section_index].values[value_index].failed;
        if failed && value != base_value {
            // Put the previous edit (or none) back.
            if let Some(i) = self.edit_index(file_index, &section, &key, &variants, occurrence) {
                self.edits.remove(i);
            }
            if let Some(previous_value) = previous_value {
                self.edits.push(ConfigEdit { file: file_index, section, key, variants, occurrence, base_value, value: previous_value });
            }
            self.rebuild_file(file_index);
            self.apply_all();
            return Err(ConfigEditError::BadValue);
        }

        Ok(())
    }

    /// Drop one edit; its assignment goes back to the disk value.
    pub fn discard_edit(&mut self, edit_index: usize) {
        let file_index = self.edits.remove(edit_index).file;
        self.rebuild_file(file_index);
        self.apply_all();
    }

    /// Drop every edit.
    pub fn discard_all(&mut self) {
        let touched = self.files_with_edits();
        self.edits.clear();
        for file_index in touched {
            self.rebuild_file(file_index);
        }
        self.apply_all();
    }

    fn files_with_edits(&self) -> Vec<usize> {
        let mut files: Vec<usize> = Vec::new();
        for edit in &self.edits {
            if !files.contains(&edit.file) {
                files.push(edit.file);
            }
        }
        files
    }

    /// Write a file's current text (base + edits) to disk; it becomes the new base. The
    /// file watcher then finds the same text and does nothing.
    pub fn flush_file(&mut self, file_index: usize) -> std::io::Result<()> {
        let file = &mut self.files[file_index];
        let Some(path) = &file.path else {
            return Err(std::io::Error::other("bundled config has no file to write"));
        };

        std::fs::write(path, &file.data)?;
        file.base = file.data.clone();
        file.base_parsed = parse_config(&self.registrations, &file.base);

        let mut i = 0;
        while i < self.edits.len() {
            if self.edits[i].file == file_index {
                self.edits.remove(i);
            }
            else {
                i += 1;
            }
        }

        self.rebuild_file(file_index);
        Ok(())
    }

    /// Flush every file that has edits. Returns the files that couldn't be written, with
    /// why; their edits are kept.
    pub fn flush_all(&mut self) -> Vec<(String, std::io::Error)> {
        let mut errors = Vec::new();
        for file_index in self.files_with_edits() {
            if let Err(e) = self.flush_file(file_index) {
                errors.push((self.files[file_index].name.clone(), e));
            }
        }
        errors
    }
}

/// One edit's value going into a file's text.
struct Splice {
    /// The value span in the base text.
    span: StringSpan,
    section_index: usize,
    value_index: usize,
    edit_index: usize,
}

fn splice_start(splice: &Splice) -> i32 {
    splice.span.start
}

/// Index of this assignment among the file's assignments with the same section name,
/// key and variants (files may repeat a section, or a key within one).
pub fn occurrence_of(parsed: &ParsedConfig, data: &[u8], section_index: usize, value_index: usize) -> u32 {
    let target_section = parsed.sections[section_index].name.str(data);
    let target = &parsed.sections[section_index].values[value_index];
    let key = target.key.str(data);
    let variants = target.variants.str(data);

    let mut count = 0;
    for (s, section) in parsed.sections.iter().enumerate() {
        if section.name.str(data) != target_section {
            continue;
        }
        for (v, assignment) in section.values.iter().enumerate() {
            if s == section_index && v == value_index {
                return count;
            }
            if assignment.key.str(data) == key && assignment.variants.str(data) == variants {
                count += 1;
            }
        }
    }
    count
}

/// (section index, value index) of the `occurrence`th assignment with this section name,
/// key and variants.
pub fn find_by_identity(parsed: &ParsedConfig, data: &[u8], section: &str, key: &str, variants: &str, occurrence: u32) -> Option<(usize, usize)> {
    let mut count = 0;
    for (s, parsed_section) in parsed.sections.iter().enumerate() {
        if parsed_section.name.str(data) != section {
            continue;
        }
        for (v, assignment) in parsed_section.values.iter().enumerate() {
            if assignment.key.str(data) == key && assignment.variants.str(data) == variants {
                if count == occurrence {
                    return Some((s, v));
                }
                count += 1;
            }
        }
    }
    None
}

fn apply_file(registrations: &mut [ConfigRegistration], variants: &BTreeMap<String, String>, file: &mut ConfigFile) {
    let data: &[u8] = &file.data;
    for section in file.parsed.sections.iter_mut() {
        let registration = &mut registrations[section.registered_config_id as usize];
        for assignment in section.values.iter_mut() {
            assignment.failed = false;

            // A plain `key = value` has no variant suffix and always applies.
            if !variants_match(variants, assignment.variants.str(data)) {
                continue;
            }

            // Support key indexes for lists of the form
            // texture[0] = demo
            // texture[1] = demo_aa
            let (key, key_index) = split_key_index(assignment.key.str(data));
            let value = assignment.value.str(data);

            let mut success = false;
            for i in 0..registration.data.fields_count() {
                if registration.data.field_name(i).eq_ignore_ascii_case(key) {
                    success = set_field_from_text(registration.data.field_mut(i), key_index, value);
                    break;
                }
            }

            if !success {
                assignment.failed = true;
                err!("[Config] Failed to set '{}' = '{}' on line {} of {}", key, value, assignment.line_number + 1, file.name);
            }
        }
    }
}

/// Parse `value` into a config field of any supported type. Returns false (leaving the
/// field as it was, except an OpaqueColor which turns pink) if it doesn't parse.
pub fn set_field_from_text(field: &mut dyn Any, key_index: Option<usize>, value: &str) -> bool {
    let mut success = false;

    if let Some(key_index) = key_index {
        if let Some(f) = field.downcast_mut::<Vec<String>>() {
            if f.len() <= key_index {
                f.resize(key_index + 1, Default::default());
            }

            f[key_index] = value.to_owned();
            return true;
        }

        err!("[Config] Only Vec<String> is supported for indexed config");
        return false;
    }

    if let Some(float_field) = field.downcast_mut::<f32>() {
        if let Ok(x) = value.parse::<f32>() {
            *float_field = x;
            success = true;
        }
    }
    else if let Some(int_field) = field.downcast_mut::<i32>() {
        if let Ok(x) = value.parse::<i32>() {
            *int_field = x;
            success = true;
        }
    }
    else if let Some(usize_field) = field.downcast_mut::<u8>() {
        if let Ok(x) = value.parse::<u8>() {
            *usize_field = x;
            success = true;
        }
    }
    else if let Some(uint_field) = field.downcast_mut::<u32>() {
        if value.starts_with("0x") && let Ok(x) = u32::from_str_radix(&value[2..], 16) {
            *uint_field = x;
            success = true;
        }
        else if let Ok(x) = value.parse::<u32>() {
            *uint_field = x;
            success = true;
        }
    }
    else if let Some(usize_field) = field.downcast_mut::<u64>() {
        if let Ok(x) = value.parse::<u64>() {
            *usize_field = x;
            success = true;
        }
    }
    else if let Some(usize_field) = field.downcast_mut::<usize>() {
        if let Ok(x) = value.parse::<usize>() {
            *usize_field = x;
            success = true;
        }
    }
    else if let Some(bool_field) = field.downcast_mut::<bool>() {
        if let Ok(x) = value.parse::<bool>() {
            *bool_field = x;
            success = true;
        }
    }
    else if let Some(string_field) = field.downcast_mut::<String>() {
        *string_field = value.to_owned();
        success = true;
    }
    else if let Some(froggy_gen_field) = field.downcast_mut::<froggy_rand::FroggyGenArgs>() {
        // Expect form
        // (-1.0, 1.0) 23
        if value.starts_with('(') && let Some(close_paren_index) = value.find(')') {
            let range = &value[1..close_paren_index];
            let rest = (&value[close_paren_index + 1..]).trim();
            if let Some((min, max)) = range.split_once(',') &&
                let Ok(min) = min.trim().parse::<f32>() &&
                let Ok(max) = max.trim().parse::<f32>() &&
                let Ok(count) = rest.parse::<u32>()
            {
                *froggy_gen_field = froggy_rand::FroggyGenArgs {
                    min,
                    max,
                    n: count,
                };

                success = true;
            }
        }
    }
    // Road Toads: one colour type, ConfigColor (alpha allowed, pink by default and after a bad value),
    // instead of Color and OpaqueColor.
    else if let Some(col_field) = field.downcast_mut::<ConfigColor>() {
        // A bad value shows as the pink default rather than keeping a stale colour.
        *col_field = ConfigColor::default();
        match crate::config_types::try_parse_color(value)
        {
            Ok(col) => {
                *col_field = ConfigColor(col);
                success = true;
            },
            Err(e) => {
                err!("[Config] Parsing Color {}", e.get_error_string());
            }
        }
    }
    else if let Some(v2_field) = field.downcast_mut::<V2>() {
        // Expect form
        // (-1.0, 1.0)
        if value.starts_with('(') && let Some(close_paren_index) = value.find(')') {
            let range = &value[1..close_paren_index];
            let _rest = (&value[close_paren_index + 1..]).trim();
            if let Some((x, y)) = range.split_once(',') &&
                let Ok(x) = x.trim().parse::<f32>() &&
                let Ok(y) = y.trim().parse::<f32>()
            {
                *v2_field = V2::new(x, y);
                success = true;
            }
        }
    }
    else if let Some(v3_field) = field.downcast_mut::<V3>() {
        // Expect form
        // (1.0, 0.5, 0.3)
        if value.starts_with('(') && let Some(close_paren_index) = value.find(')') {
            let range = &value[1..close_paren_index];
            if let Some((x, rest)) = range.split_once(',') &&
                let Some((y, z)) = rest.split_once(',') &&
                let Ok(x) = x.trim().parse::<f32>() &&
                let Ok(y) = y.trim().parse::<f32>() &&
                let Ok(z) = z.trim().parse::<f32>()
            {
                *v3_field = V3::new(x, y, z);
                success = true;
            }
        }
    }
    else if let Some(aarect_field) = field.downcast_mut::<AARectangle>() {
        // Expect form
        // (-1.0, 1.0, 20, 30)
        if value.starts_with('(') && let Some(close_paren_index) = value.find(')') {
            let range = &value[1..close_paren_index];
            let _rest = (&value[close_paren_index + 1..]).trim();

            if let Some((x, rest)) = range.split_once(',') &&
                let Some((y, rest)) = rest.split_once(',') &&
                let Some((w, h)) = rest.split_once(',') &&
                let Ok(x) = x.trim().parse::<f32>() &&
                let Ok(y) = y.trim().parse::<f32>() &&
                let Ok(w) = w.trim().parse::<f32>() &&
                let Ok(h) = h.trim().parse::<f32>()
            {
                *aarect_field = AARectangle {
                    x, y, w, h,
                };
                success = true;
            }
        }
    }
    else if let Some(adsr_field) = field.downcast_mut::<crate::config_types::Adsr>() {
        // Expect form
        // 500 | 0 | 10000 | 50000

        // @Perf
        let splits = value.split('|').collect::<Vec<_>>();
        if (splits.len() != 4)
        {
            err!("[Config] ADSR field expects a value of the form '500 | 0 | 10000 | 50000', found {} values", splits.len());
            return false;
        }

        success = true;
        for i in 0..4 {
            let trimmed = splits[i].trim();
            if let Ok(x) = trimmed.parse::<f32>() {
                match i {
                    0 => { adsr_field.attack = x; },
                    1 => { adsr_field.decay = x; },
                    2 => { adsr_field.sustain = x; },
                    3 => { adsr_field.release = x; },
                    _ => {},
                }
            }
            else {
                success = false;
                err!("[Config] ADSR field, could not parse '{}' as an f32", trimmed);
            }
        }
    }
    else {
        err!("[Config] Unsupported field type");
    }

    success
}

/// Parse an ini file's text into sections and assignments with spans. Sections no
/// registration claims are skipped.
pub fn parse_config(registrations: &[ConfigRegistration], data: &[u8]) -> ParsedConfig {
    let mut parsed_sections: Vec<ParsedConfigSection> = vec![];
    let mut current_section: Option<ParsedConfigSection> = None;

    let lines = split_lines(data);
    for (line_number, ls) in lines.iter().enumerate()
    {
        let mut line_span = *ls;

        if let Some((before_comment, _)) = line_span.split_once(b'#', data)
        {
            line_span = before_comment;
        }

        if let Some((before_comment, _)) = line_span.split_once(b';', data)
        {
            line_span = before_comment;
        }

        // Trimming here means `[Section] ` is still a header; otherwise it would fall
        // through and its keys would land on the previous section.
        line_span = line_span.trim_whitespace(data);

        if line_span.is_empty()
        {
            continue;
        }

        if line_span.len() > 2 && line_span.starts_with(b'[', data) && line_span.ends_with(b']', data) {
            let name_span = line_span.trim_start(1).trim_end(1);
            let name = name_span.str(data);

            if let Some(x) = current_section.take() {
                parsed_sections.push(x);
            }

            let mut found = false;
            for (i, registration) in registrations.iter().enumerate() {
                if (registration.name.eq_ignore_ascii_case(name)) {
                    found = true;
                    current_section = Some(ParsedConfigSection {
                        name: name_span,
                        registered_config_id: i as i32,
                        values: Vec::default(),
                    });
                }
            }

            if (!found) {
                // Not registered in this build; skip the section quietly.
                current_section = None;
            }

            continue;
        }

        if let Some(parsed_section) = current_section.as_mut() &&
            let Some((before_assignment_span, value_span)) = line_span.split_once(b'=', data) {

            let mut key_span = before_assignment_span;
            let mut variant_span = StringSpan::default();

            if let Some((x, y)) = before_assignment_span.split_once(b'&', data) {
                key_span = x;
                variant_span = y;
            }

            parsed_section.values.push(ParsedConfigAssignment {
                line_number : line_number as i32,
                key: key_span.trim_whitespace(data),
                variants: variant_span.trim_whitespace(data),
                value: value_span.trim_whitespace(data),
                edited: false,
                failed: false,
            });
        }
    }

    if let Some(x) = current_section.take() {
        parsed_sections.push(x);
    }

    ParsedConfig {
        sections: parsed_sections,
    }
}

#[derive(Clone)]
pub struct ParsedConfig
{
    pub sections: Vec<ParsedConfigSection>,
}

#[derive(Clone)]
pub struct ParsedConfigSection
{
    pub name: StringSpan,
    pub registered_config_id: i32,
    pub values: Vec<ParsedConfigAssignment>,
}

#[derive(Clone, Copy)]
pub struct ParsedConfigAssignment
{
    pub line_number: i32,
    pub key: StringSpan,
    pub variants: StringSpan,
    pub value: StringSpan,
    /// The value comes from an in-game edit (only ever set in `ConfigFile::parsed`).
    pub edited: bool,
    /// The last apply couldn't set the field from this line (unknown key or bad value).
    pub failed: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct StringSpan
{
    pub start: i32,
    pub end: i32,
}

impl StringSpan
{
    #[inline]
    pub fn new(start: i32, end: i32) -> Self {
        Self {
            start,
            end,
        }
    }

    #[inline]
    pub fn is_empty(self) -> bool {
        self.end <= self.start
    }

    #[inline]
    pub fn str(self, bs: &[u8]) -> &str
    {
        unsafe {
            std::str::from_utf8_unchecked(&bs[(self.start) as usize .. (self.end) as usize])
        }
    }

    /// Splits at the first `split` byte inside this span, never outside it. The returned
    /// spans exclude the split byte.
    pub fn split_once(self, split: u8, bs: &[u8]) -> Option<(StringSpan, StringSpan)>
    {
        for cur in self.start..self.end {
            if bs[cur as usize] == split {
                return Some((Self::new(self.start, cur), Self::new(cur + 1, self.end)));
            }
        }

        None
    }

    pub fn starts_with(self, start_char: u8, bs: &[u8]) -> bool {
        if self.is_empty() {
            return false;
        }

        bs[self.start as usize] == start_char
    }

    pub fn ends_with(self, end_char: u8, bs: &[u8]) -> bool {
        if self.is_empty() {
            return false;
        }

        bs[(self.end - 1) as usize] == end_char
    }

    pub fn trim_whitespace(self, bs: &[u8]) -> Self {
        let mut start = self.start;
        let mut end = self.end;

        while start < end && bs[start as usize].is_ascii_whitespace() {
            start += 1;
        }

        while end > start && bs[(end - 1) as usize].is_ascii_whitespace() {
            end -= 1;
        }

        Self::new(start, end).normalize()
    }

    pub fn trim_start(self, trim: i32) -> Self {
        Self {
            start: (self.start + trim).min(self.end),
            end: self.end,
        }.normalize()
    }

    pub fn trim_end(self, trim: i32) -> Self {
        Self {
            start: self.start,
            end: (self.end - trim).max(self.start),
        }.normalize()
    }

    #[inline]
    pub fn len(self) -> i32 {
        self.end - self.start
    }

    #[inline]
    pub fn normalize(self) -> Self {
        if self.is_empty() {
            Self::default()
        }
        else {
            self
        }
    }
}

pub fn split_lines(bs: &[u8]) -> Vec<StringSpan>
{
    // @Perf, doesn't batch search + allocates
    let mut lines = Vec::default();

    let mut cur_line_start: i32 = 0;

    for i in 0..bs.len()
    {
        if bs[i] == b'\n' {
            lines.push(trim_line_end(StringSpan {
                start: cur_line_start,
                end: i as i32,
            }, bs));

            cur_line_start = (i as i32) + 1;
        }
    }

    if bs.len() as i32 >= cur_line_start {
        lines.push(trim_line_end(StringSpan {
            start: cur_line_start,
            end: bs.len() as i32,
        }, bs));
    }

    lines
}

fn trim_line_end(span: StringSpan, bs: &[u8]) -> StringSpan {
    if span.ends_with(b'\r', bs) {
        span.trim_end(1)
    }
    else {
        span
    }
}

#[cfg(test)]
mod tests;
