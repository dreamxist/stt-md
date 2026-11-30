//! Putting the text where the cursor is: on the pasteboard, ⌘V, and then
//! the pasteboard back to what it held.
//!
//! The order of the steps is the part worth testing, so the pasteboard and
//! the keystroke sit behind traits and the real ones live in `macos`.

/// One pasteboard item: every representation it had, by type.
pub type Item = Vec<(String, Vec<u8>)>;

pub trait Pasteboard {
    /// Everything on the pasteboard right now.
    fn snapshot(&self) -> Vec<Item>;
    /// Replaces the contents with `text`; returns the change count after.
    fn write_text(&self, text: &str) -> i64;
    /// Goes up every time anyone writes to the pasteboard.
    fn change_count(&self) -> i64;
    fn restore(&self, items: &[Item]);
}

pub trait Keystrokes {
    /// Whether this process may post key events (Accessibility).
    fn allowed(&self) -> bool;
    /// Sends ⌘V to the app in front. `false` when the event could not be made.
    fn paste(&self) -> bool;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inserted {
    /// ⌘V was sent and the pasteboard is back as it was.
    Pasted,
    /// No permission to send keys: the text is on the pasteboard, for the
    /// user to paste by hand.
    OnPasteboard,
}

/// `settle` waits for the app in front to read the pasteboard after ⌘V.
///
/// What was on the pasteboard is only put back if nothing else wrote to it
/// in the meantime: someone who copies something during that wait meant to.
pub fn insert(pasteboard: &dyn Pasteboard, keys: &dyn Keystrokes, text: &str, settle: impl FnOnce()) -> Inserted {
    if !keys.allowed() {
        pasteboard.write_text(text);
        return Inserted::OnPasteboard;
    }
    let before = pasteboard.snapshot();
    let written = pasteboard.write_text(text);
    if !keys.paste() {
        return Inserted::OnPasteboard;
    }
    settle();
    if pasteboard.change_count() == written {
        pasteboard.restore(&before);
    }
    Inserted::Pasted
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    struct FakeBoard {
        items: RefCell<Vec<Item>>,
        count: Cell<i64>,
        log: RefCell<Vec<String>>,
    }

    fn text_item(text: &str) -> Item {
        vec![("public.utf8-plain-text".to_string(), text.as_bytes().to_vec())]
    }

    impl FakeBoard {
        fn holding(items: Vec<Item>) -> Self {
            Self { items: RefCell::new(items), count: Cell::new(40), ..Default::default() }
        }

        fn text(&self) -> Option<String> {
            let items = self.items.borrow();
            let (_, bytes) = items.first()?.first()?;
            String::from_utf8(bytes.clone()).ok()
        }

        fn bump(&self) -> i64 {
            self.count.set(self.count.get() + 1);
            self.count.get()
        }
    }

    impl Pasteboard for FakeBoard {
        fn snapshot(&self) -> Vec<Item> {
            self.log.borrow_mut().push("snapshot".into());
            self.items.borrow().clone()
        }
        fn write_text(&self, text: &str) -> i64 {
            self.log.borrow_mut().push(format!("write {text}"));
            *self.items.borrow_mut() = vec![text_item(text)];
            self.bump()
        }
        fn change_count(&self) -> i64 {
            self.count.get()
        }
        fn restore(&self, items: &[Item]) {
            self.log.borrow_mut().push("restore".into());
            *self.items.borrow_mut() = items.to_vec();
            self.bump();
        }
    }

    struct FakeKeys<'a> {
        allowed: bool,
        works: bool,
        /// What the pasteboard held at the moment ⌘V arrived.
        pasted: RefCell<Vec<Option<String>>>,
        board: &'a FakeBoard,
    }

    impl<'a> FakeKeys<'a> {
        fn new(board: &'a FakeBoard, allowed: bool, works: bool) -> Self {
            Self { allowed, works, pasted: RefCell::new(Vec::new()), board }
        }
    }

    impl Keystrokes for FakeKeys<'_> {
        fn allowed(&self) -> bool {
            self.allowed
        }
        fn paste(&self) -> bool {
            if self.works {
                self.pasted.borrow_mut().push(self.board.text());
            }
            self.works
        }
    }

    #[test]
    fn the_text_is_pasted_and_the_pasteboard_put_back() {
        let image: Item = vec![("public.png".into(), vec![1, 2, 3]), ("public.tiff".into(), vec![4])];
        let before = vec![text_item("lo que había"), image];
        let board = FakeBoard::holding(before.clone());
        let keys = FakeKeys::new(&board, true, true);
        let settled = Cell::new(false);

        let result = insert(&board, &keys, "Hola, ¿cómo estás?", || settled.set(true));

        assert_eq!(result, Inserted::Pasted);
        assert!(settled.get());
        assert_eq!(*keys.pasted.borrow(), vec![Some("Hola, ¿cómo estás?".to_string())]);
        // Every item and every type, not just the text.
        assert_eq!(*board.items.borrow(), before);
        assert_eq!(*board.log.borrow(), vec!["snapshot", "write Hola, ¿cómo estás?", "restore"]);
    }

    #[test]
    fn an_empty_pasteboard_is_left_empty() {
        let board = FakeBoard::holding(Vec::new());
        let keys = FakeKeys::new(&board, true, true);
        assert_eq!(insert(&board, &keys, "Hola.", || {}), Inserted::Pasted);
        assert!(board.items.borrow().is_empty());
    }

    #[test]
    fn without_permission_the_text_stays_on_the_pasteboard() {
        let board = FakeBoard::holding(vec![text_item("lo que había")]);
        let keys = FakeKeys::new(&board, false, true);
        let settled = Cell::new(false);

        let result = insert(&board, &keys, "Hola.", || settled.set(true));

        assert_eq!(result, Inserted::OnPasteboard);
        assert_eq!(board.text().as_deref(), Some("Hola."));
        assert!(keys.pasted.borrow().is_empty());
        assert!(!settled.get(), "nothing to wait for when nothing was pasted");
        assert_eq!(*board.log.borrow(), vec!["write Hola."]);
    }

    #[test]
    fn a_keystroke_that_fails_leaves_the_text_to_paste_by_hand() {
        let board = FakeBoard::holding(vec![text_item("lo que había")]);
        let keys = FakeKeys::new(&board, true, false);
        assert_eq!(insert(&board, &keys, "Hola.", || {}), Inserted::OnPasteboard);
        assert_eq!(board.text().as_deref(), Some("Hola."));
    }

    #[test]
    fn something_copied_during_the_wait_is_not_overwritten() {
        let board = FakeBoard::holding(vec![text_item("lo que había")]);
        let keys = FakeKeys::new(&board, true, true);
        let result = insert(&board, &keys, "Hola.", || {
            // The user copies something else while the paste settles.
            *board.items.borrow_mut() = vec![text_item("copiado después")];
            board.bump();
        });
        assert_eq!(result, Inserted::Pasted);
        assert_eq!(board.text().as_deref(), Some("copiado después"));
        assert!(!board.log.borrow().contains(&"restore".to_string()));
    }
}
