//! Lightweight line-preserving INI / KConfig editor shared by `kde_setup` and `layout_sync`.
//!
//! Preserves comments, blank lines, section ordering, and unrelated keys verbatim.

/// In-memory line-preserving INI document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IniDocument {
    lines: Vec<String>,
}

impl IniDocument {
    /// Parse an INI document from text while preserving all lines and comments.
    #[must_use]
    pub fn parse(content: &str) -> Self {
        Self {
            lines: content.lines().map(ToOwned::to_owned).collect(),
        }
    }

    /// Serialize the document back to text ending with a trailing newline (or empty string if empty).
    #[must_use]
    pub fn to_string_with_trailing_newline(&self) -> String {
        if self.lines.is_empty() {
            return String::new();
        }
        let mut out = self.lines.join("\n");
        out.push('\n');
        out
    }

    /// Return `(header_idx, end_idx)` for `[section]`, where `end_idx` is the index of the next
    /// section header or `self.lines.len()`.
    fn section_bounds(&self, section: &str) -> Option<(usize, usize)> {
        let mut start = None;
        for (idx, line) in self.lines.iter().enumerate() {
            let trimmed = line.trim();
            if let Some(name) = section_header_name(trimmed) {
                if let Some(header_idx) = start {
                    return Some((header_idx, idx));
                }
                if name == section {
                    start = Some(idx);
                }
            }
        }
        start.map(|header_idx| (header_idx, self.lines.len()))
    }

    fn insert_pos_in_section(&self, header_idx: usize, end_idx: usize) -> usize {
        let mut pos = end_idx;
        while pos > header_idx + 1 && self.lines[pos - 1].trim().is_empty() {
            pos -= 1;
        }
        pos
    }

    fn append_section(&mut self, section: &str, line: String) {
        if !self.lines.is_empty() && !self.lines.last().is_some_and(String::is_empty) {
            self.lines.push(String::new());
        }
        self.lines.push(format!("[{section}]"));
        self.lines.push(line);
    }

    /// Read the raw value after `key=` inside `[section]`, ignoring comments.
    #[must_use]
    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        let (header_idx, end_idx) = self.section_bounds(section)?;
        for line in &self.lines[header_idx + 1..end_idx] {
            let trimmed = line.trim();
            if is_comment_or_empty(trimmed) {
                continue;
            }
            if let Some((k, v)) = trimmed.split_once('=')
                && k.trim() == key
            {
                return Some(v);
            }
        }
        None
    }

    /// Return the first non-comment trimmed line in `[section]` matching `predicate`.
    #[must_use]
    pub fn get_matching_line<F>(&self, section: &str, mut predicate: F) -> Option<&str>
    where
        F: FnMut(&str) -> bool,
    {
        let (header_idx, end_idx) = self.section_bounds(section)?;
        for line in &self.lines[header_idx + 1..end_idx] {
            let trimmed = line.trim();
            if !is_comment_or_empty(trimmed) && predicate(trimmed) {
                return Some(trimmed);
            }
        }
        None
    }

    /// Set `key=value` inside `[section]`, creating `[section]` if absent.
    /// Returns `true` if the document was modified.
    pub fn set(&mut self, section: &str, key: &str, value: &str) -> bool {
        let formatted = format!("{key}={value}");
        if let Some((header_idx, end_idx)) = self.section_bounds(section) {
            for line in &mut self.lines[header_idx + 1..end_idx] {
                let trimmed = line.trim();
                if is_comment_or_empty(trimmed) {
                    continue;
                }
                if let Some((k, _)) = trimmed.split_once('=')
                    && k.trim() == key
                {
                    if trimmed == formatted {
                        return false;
                    }
                    *line = formatted;
                    return true;
                }
            }
            let pos = self.insert_pos_in_section(header_idx, end_idx);
            self.lines.insert(pos, formatted);
            true
        } else {
            self.append_section(section, formatted);
            true
        }
    }

    /// Replace the first non-comment line in `[section]` matching `predicate` with `new_line`,
    /// or insert `new_line` in `[section]` (creating `[section]` if absent).
    /// Returns `true` if the document was modified.
    pub fn set_or_replace_matching<F>(
        &mut self,
        section: &str,
        mut predicate: F,
        new_line: &str,
    ) -> bool
    where
        F: FnMut(&str) -> bool,
    {
        if let Some((header_idx, end_idx)) = self.section_bounds(section) {
            for line in &mut self.lines[header_idx + 1..end_idx] {
                let trimmed = line.trim();
                if !is_comment_or_empty(trimmed) && predicate(trimmed) {
                    if trimmed == new_line {
                        return false;
                    }
                    *line = new_line.to_owned();
                    return true;
                }
            }
            let pos = self.insert_pos_in_section(header_idx, end_idx);
            self.lines.insert(pos, new_line.to_owned());
            true
        } else {
            self.append_section(section, new_line.to_owned());
            true
        }
    }

    /// Remove all non-comment entries with exact key `key` inside `[section]`.
    /// Returns `true` if any line was removed.
    pub fn remove(&mut self, section: &str, key: &str) -> bool {
        self.remove_matching(section, |trimmed| {
            trimmed
                .split_once('=')
                .is_some_and(|(k, _)| k.trim() == key)
        })
    }

    /// Remove all non-comment lines inside `[section]` matching `predicate`.
    /// Returns `true` if any line was removed.
    pub fn remove_matching<F>(&mut self, section: &str, predicate: F) -> bool
    where
        F: FnMut(&str) -> bool,
    {
        self.replace_or_remove_matching(section, predicate, None)
    }

    /// For non-comment lines inside `[section]` matching `predicate`: replace the first match
    /// with `replacement` (when `Some`) and remove any remaining matches (or remove all matches
    /// when `replacement` is `None`). Returns `true` if the document was modified.
    pub fn replace_or_remove_matching<F>(
        &mut self,
        section: &str,
        mut predicate: F,
        replacement: Option<&str>,
    ) -> bool
    where
        F: FnMut(&str) -> bool,
    {
        let Some((header_idx, end_idx)) = self.section_bounds(section) else {
            return false;
        };

        let mut changed = false;
        let mut replaced_once = false;
        let mut updated_section = Vec::with_capacity(end_idx - (header_idx + 1));

        for line in &self.lines[header_idx + 1..end_idx] {
            let trimmed = line.trim();
            if !is_comment_or_empty(trimmed) && predicate(trimmed) {
                if !replaced_once && let Some(rep) = replacement {
                    if trimmed != rep {
                        changed = true;
                    }
                    updated_section.push(rep.to_owned());
                    replaced_once = true;
                } else {
                    changed = true;
                }
            } else {
                updated_section.push(line.clone());
            }
        }

        if changed {
            self.lines.splice(header_idx + 1..end_idx, updated_section);
        }
        changed
    }
}

fn section_header_name(trimmed: &str) -> Option<&str> {
    trimmed
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
}

fn is_comment_or_empty(trimmed: &str) -> bool {
    trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ini_creates_missing_section_and_is_idempotent() {
        let mut doc = IniDocument::parse("");
        assert!(doc.set("Layout", "LayoutList", "us,ua"));
        assert!(doc.set("Layout", "Use", "true"));
        assert_eq!(
            doc.to_string_with_trailing_newline(),
            "[Layout]\nLayoutList=us,ua\nUse=true\n"
        );

        // Re-setting identical values must report unchanged and preserve output.
        assert!(!doc.set("Layout", "LayoutList", "us,ua"));
        assert!(!doc.set("Layout", "Use", "true"));
        assert_eq!(
            doc.to_string_with_trailing_newline(),
            "[Layout]\nLayoutList=us,ua\nUse=true\n"
        );

        // Appending a new section to an existing document inserts a blank line separator.
        let mut existing = IniDocument::parse("[General]\nShowFlag=true\n");
        assert!(existing.set("Layout", "Use", "true"));
        assert_eq!(
            existing.to_string_with_trailing_newline(),
            "[General]\nShowFlag=true\n\n[Layout]\nUse=true\n"
        );
    }

    #[test]
    fn ini_updates_inserts_and_removes_keys_preserving_comments_and_sections() {
        let initial = "\
# global header
[General]
Use=false

[Layout]
# LayoutList=commented
; Use=commented
Use=false

[Windows]
FocusPolicy=ClickToFocus
";
        let mut doc = IniDocument::parse(initial);
        assert_eq!(doc.get("Layout", "LayoutList"), None);
        assert_eq!(doc.get("Layout", "Use"), Some("false"));
        assert_eq!(doc.get("General", "Use"), Some("false"));

        assert!(doc.set("Layout", "Use", "true"));
        assert!(doc.set("Layout", "LayoutList", "us,de"));
        let updated = doc.to_string_with_trailing_newline();
        assert_eq!(
            updated,
            "\
# global header
[General]
Use=false

[Layout]
# LayoutList=commented
; Use=commented
Use=true
LayoutList=us,de

[Windows]
FocusPolicy=ClickToFocus
"
        );

        assert!(doc.remove("Layout", "Use"));
        assert!(!doc.remove("Layout", "Use"));
        assert_eq!(doc.get("Layout", "Use"), None);
        assert_eq!(doc.get("General", "Use"), Some("false"));
        let after_remove = doc.to_string_with_trailing_newline();
        assert!(after_remove.contains("# LayoutList=commented"));
        assert!(after_remove.contains("; Use=commented"));
        assert!(after_remove.contains("[Windows]\nFocusPolicy=ClickToFocus\n"));
    }

    #[test]
    fn ini_matching_helpers_handle_kconfig_flags_and_duplicate_cleanup() {
        let initial = "\
[Wayland]
# InputMethod=ignored
InputMethod[$e]=/usr/share/applications/wlboard-im.desktop
InputMethod=/usr/share/applications/wlboard-im.desktop
EnablePrimarySelection=true
";
        let mut doc = IniDocument::parse(initial);
        let is_im = |line: &str| {
            line.split_once('=').is_some_and(|(k, _)| {
                let k = k.trim();
                k == "InputMethod" || (k.starts_with("InputMethod[") && k.ends_with(']'))
            })
        };

        assert_eq!(
            doc.get_matching_line("Wayland", is_im),
            Some("InputMethod[$e]=/usr/share/applications/wlboard-im.desktop")
        );

        // Replacing matching lines with a single restored entry collapses duplicates cleanly.
        assert!(doc.replace_or_remove_matching(
            "Wayland",
            is_im,
            Some("InputMethod=/usr/share/applications/org.kde.maliit.desktop"),
        ));
        assert_eq!(
            doc.to_string_with_trailing_newline(),
            "\
[Wayland]
# InputMethod=ignored
InputMethod=/usr/share/applications/org.kde.maliit.desktop
EnablePrimarySelection=true
"
        );

        // Removing with None deletes matching entries while leaving comments intact.
        assert!(doc.remove_matching("Wayland", is_im));
        assert_eq!(
            doc.to_string_with_trailing_newline(),
            "\
[Wayland]
# InputMethod=ignored
EnablePrimarySelection=true
"
        );
    }
}
