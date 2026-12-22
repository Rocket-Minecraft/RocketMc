//! `/help`-style paged command listings.
//!
//! ```rust,ignore
//! let help = HelpBook::new("&6MyPlugin Help").entry("/home", "Teleport home").entry("/sethome", "Save a home");
//! for line in help.render(1, 8) { player.send_message(&line); }
//! ```

/// A titled list of `(usage, description)` entries.
#[derive(Debug, Clone)]
pub struct HelpBook {
    title: String,
    entries: Vec<(String, String)>,
}

impl HelpBook {
    /// Creates a help book with a (colour-coded) title.
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            entries: Vec::new(),
        }
    }

    /// Adds an entry.
    #[must_use]
    pub fn entry(mut self, usage: impl Into<String>, description: impl Into<String>) -> Self {
        self.entries.push((usage.into(), description.into()));
        self
    }

    /// Number of pages for `per_page` entries each.
    #[must_use]
    pub fn page_count(&self, per_page: usize) -> usize {
        self.entries.len().div_ceil(per_page.max(1)).max(1)
    }

    /// Renders page `page` (1-based; out-of-range pages are clamped).
    #[must_use]
    pub fn render(&self, page: usize, per_page: usize) -> Vec<String> {
        let per_page = per_page.max(1);
        let pages = self.page_count(per_page);
        let page = page.clamp(1, pages);
        let mut lines = vec![format!("{} &8({page}/{pages})", self.title)];
        for (usage, desc) in self
            .entries
            .iter()
            .skip((page - 1) * per_page)
            .take(per_page)
        {
            lines.push(format!("&e{usage} &8- &7{desc}"));
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_clamped() {
        let h = HelpBook::new("T")
            .entry("/a", "x")
            .entry("/b", "y")
            .entry("/c", "z");
        assert_eq!(h.page_count(2), 2);
        assert_eq!(h.render(9, 2).len(), 2);
        assert!(h.render(0, 2)[0].contains("(1/2)"));
    }
}
