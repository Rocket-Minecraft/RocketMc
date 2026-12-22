//! Paging helpers for list commands (`/home list 2`, help screens, leaderboards).
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::pagination::Paginator;
//!
//! let pages = Paginator::new(&homes, 8);
//! let page = pages.page(args.get(1).and_then(|s| s.parse().ok()).unwrap_or(1));
//! // page.items, page.number, page.total_pages
//! ```

/// Splits a slice into fixed-size pages (1-based page numbers).
#[derive(Debug, Clone, Copy)]
pub struct Paginator<'a, T> {
    items: &'a [T],
    per_page: usize,
}

/// One page of results.
#[derive(Debug, Clone, Copy)]
pub struct Page<'a, T> {
    /// Items on this page.
    pub items: &'a [T],
    /// 1-based page number (clamped into range).
    pub number: usize,
    /// Total number of pages (at least 1).
    pub total_pages: usize,
    /// Total number of items across all pages.
    pub total_items: usize,
}

impl<T> Page<'_, T> {
    /// Whether a later page exists.
    #[must_use]
    pub const fn has_next(&self) -> bool {
        self.number < self.total_pages
    }

    /// Whether an earlier page exists.
    #[must_use]
    pub const fn has_previous(&self) -> bool {
        self.number > 1
    }

    /// A `"Page 2/5"` style label.
    #[must_use]
    pub fn label(&self) -> String {
        format!("Page {}/{}", self.number, self.total_pages)
    }
}

impl<'a, T> Paginator<'a, T> {
    /// Creates a paginator. `per_page` is raised to at least 1.
    #[must_use]
    pub const fn new(items: &'a [T], per_page: usize) -> Self {
        Self {
            items,
            per_page: if per_page == 0 { 1 } else { per_page },
        }
    }

    /// Total number of pages (at least 1, even for an empty list).
    #[must_use]
    pub const fn total_pages(&self) -> usize {
        let n = self.items.len().div_ceil(self.per_page);
        if n == 0 { 1 } else { n }
    }

    /// Returns page `number` (1-based). Out-of-range numbers are clamped.
    #[must_use]
    pub fn page(&self, number: usize) -> Page<'a, T> {
        let total_pages = self.total_pages();
        let number = number.clamp(1, total_pages);
        let start = (number - 1) * self.per_page;
        let end = (start + self.per_page).min(self.items.len());
        Page {
            items: &self.items[start..end],
            number,
            total_pages,
            total_items: self.items.len(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_and_clamping() {
        let data: Vec<u32> = (1..=10).collect();
        let p = Paginator::new(&data, 4);
        assert_eq!(p.total_pages(), 3);
        assert_eq!(p.page(3).items, &[9, 10]);
        assert_eq!(p.page(99).number, 3);
        assert_eq!(p.page(0).items, &[1, 2, 3, 4]);
        assert_eq!(Paginator::<u8>::new(&[], 5).page(1).total_pages, 1);
    }
}
