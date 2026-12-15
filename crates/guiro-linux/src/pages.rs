//! GTK 4.18 answers `GetExtents(Window)` wrongly below a stack page.
//!
//! The toolkit adds up, from the element to the window, the bounds each
//! element has inside its parent. A `GtkStackPage` is an accessible of its own
//! between the stack and the page's widget, and it answers *the widget's*
//! bounds as its own (`gtk_stack_page_accessible_get_bounds`): the widget's
//! offset inside the stack is counted for the page and once more for the
//! widget, so the widget and everything below it lie that far right and down.
//! gnome-calculator 48 (GTK 4.18.6) puts its keypad in such a page with a
//! margin of 12: every key is `+12,+12` (a crop of the key's `bounds` showed
//! the key shifted by 12 px, at every display scale).
//!
//! A page and its widget have the same size, and the toolkit puts the widget
//! elsewhere than the page: no layout does that on purpose, a child as big as
//! its parent cannot be moved within it. That is how the doubled offset is
//! found from the extents alone, as the walk of the tree goes down. For an
//! element that did not come down that way, the extents of its ancestors are
//! read by climbing to its window (`node::climb`).

use guiro_core::Bounds;

/// What an element needs from the elements above it to place itself in its
/// window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Above {
    /// Its parent's `GetExtents(Window)` as the toolkit answered, in the
    /// toolkit's units. `None` where the parent has none (an application).
    pub(crate) parent: Option<Bounds>,
    /// How far the toolkit's window coordinates of the parent, and of
    /// everything below it, lie right and down of where the elements are.
    pub(crate) off: (i32, i32),
}

impl Above {
    /// How far the window coordinates of an element with extents `own` lie
    /// off: as far as its parent's do, and by the offset of the page's widget
    /// when `own` is one.
    pub(crate) fn off_of(&self, own: Bounds) -> (i32, i32) {
        let Some(parent) = self.parent else {
            return self.off;
        };
        let moved_within_its_size = own.w > 0
            && own.h > 0
            && own.w == parent.w
            && own.h == parent.h
            && (own.x, own.y) != (parent.x, parent.y);
        if moved_within_its_size {
            (self.off.0 + own.x - parent.x, self.off.1 + own.y - parent.y)
        } else {
            self.off
        }
    }

    /// What the children of an element with extents `own` need.
    pub(crate) fn below(&self, own: Option<Bounds>) -> Self {
        match own {
            Some(own) => Self {
                parent: Some(own),
                off: self.off_of(own),
            },
            None => Self {
                parent: None,
                off: self.off,
            },
        }
    }

    /// What an element needs, from the extents of its ancestors, the one
    /// nearest the window first.
    pub(crate) fn of_chain(ancestors: impl IntoIterator<Item = Option<Bounds>>) -> Self {
        ancestors
            .into_iter()
            .fold(Self::default(), |above, own| above.below(own))
    }
}

/// `own` where the element is, not where the toolkit counted it.
pub(crate) fn mended(own: Bounds, off: (i32, i32)) -> Bounds {
    Bounds {
        x: own.x - off.0,
        y: own.y - off.1,
        ..own
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(x: i32, y: i32, w: i32, h: i32) -> Bounds {
        Bounds { x, y, w, h }
    }

    fn above_of(chain: &[(i32, i32, i32, i32)]) -> Above {
        Above::of_chain(chain.iter().map(|&(x, y, w, h)| Some(b(x, y, w, h))))
    }

    /// gnome-calculator 48 (GTK 4.18.6), `GetExtents(Window)` of the keypad
    /// from the window down, as measured on the Debian stand 2026-12-15. The
    /// page `(12,368)` and its widget `(24,380)` are one rectangle in two
    /// places: the keypad is 366 wide between margins of 12 in a window of
    /// 390, so it starts at 12.
    const KEYPAD: [(i32, i32, i32, i32); 6] = [
        (0, 0, 390, 616),    // the window
        (0, 46, 390, 570),   // its content
        (0, 356, 390, 260),  // the stack
        (12, 368, 366, 236), // its page
        (24, 380, 366, 236), // the widget of the page
        (24, 380, 366, 236), // the grid in it
    ];

    #[test]
    fn a_key_below_a_stack_page_moves_back_by_the_pages_offset() {
        let above = above_of(&KEYPAD);
        assert_eq!(above.off, (12, 12));
        let seven = b(24, 428, 70, 44);
        assert_eq!(mended(seven, above.off_of(seven)), b(12, 416, 70, 44));
        // Five keys of 70 and four gaps of 4 fill the 366 between the
        // margins: «π», the last of the first row, ends 12 before the edge.
        let pi = b(320, 380, 70, 44);
        assert_eq!(mended(pi, above.off_of(pi)).x + pi.w, 390 - 12);
        // And the equals key, two rows high, ends 12 above the window's edge.
        let equals = b(320, 524, 70, 92);
        assert_eq!(mended(equals, above.off_of(equals)).y + equals.h, 616 - 12);
    }

    #[test]
    fn the_page_and_what_is_above_it_are_where_the_toolkit_says() {
        // Only the page's widget and below it are moved: the page is the first
        // of the two equal rectangles, and is not as big as the stack.
        let stack = above_of(&KEYPAD[..3]);
        assert_eq!(stack.off_of(b(12, 368, 366, 236)), (0, 0));
        let page = above_of(&KEYPAD[..4]);
        assert_eq!(page.off, (0, 0));
        assert_eq!(page.off_of(b(24, 380, 366, 236)), (12, 12));
    }

    #[test]
    fn the_rest_of_the_tree_is_not_touched() {
        // A stack that fills its parent where it is, a header bar a pixel wider
        // than its box on each side (GTK draws the border so), a label in a
        // button: none is a child as big as its parent that was moved.
        let above = above_of(&KEYPAD[..2]);
        for own in [
            b(0, 46, 390, 570),
            b(-1, 0, 392, 46),
            b(24, 476, 62, 40),
            b(7, 7, 390, 0),
        ] {
            assert_eq!(above.off_of(own), (0, 0), "{own:?}");
        }
        // No extents for the parent (an application) and none for the element:
        // nothing is known, nothing is moved.
        assert_eq!(Above::default().off_of(b(5, 5, 10, 10)), (0, 0));
        let unknown = above_of(&KEYPAD[..2]).below(None);
        assert_eq!(unknown.off_of(b(5, 5, 10, 10)), (0, 0));
    }

    #[test]
    fn pages_in_pages_add_up() {
        // A stack in a page of a stack: the page at 12, a widget the toolkit
        // puts at 24; its own page 6 further in, and the widget of that page
        // another 6. The widget of the inner page is 12 + 6 inside the window.
        let nested = above_of(&[
            (0, 0, 100, 100),
            (12, 12, 50, 50),
            (24, 24, 50, 50),
            (30, 30, 20, 20),
        ]);
        assert_eq!(nested.off, (12, 12));
        let inner = b(36, 36, 20, 20);
        assert_eq!(nested.off_of(inner), (18, 18));
        assert_eq!(mended(inner, nested.off_of(inner)), b(18, 18, 20, 20));
    }
}
