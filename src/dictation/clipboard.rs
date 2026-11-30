//! Putting the text into the frontmost app: pasteboard, ⌘V, then the
//! previous pasteboard back. The logic is here behind traits so it can be
//! tested; `macos.rs` has the real pasteboard and keyboard.

use std::time::Duration;

/// Everything that was on the pasteboard: per item, each type and its bytes,
/// so images and files survive a dictation, not only text.
pub type Snapshot = Vec<Vec<(String, Vec<u8>)>>;

pub trait Pasteboard {
    fn snapshot(&mut self) -> Snapshot;
    fn set_text(&mut self, text: &str);
    fn restore(&mut self, snapshot: &Snapshot);
    /// `NSPasteboard.changeCount`: goes up on every write by anyone.
    fn change_count(&mut self) -> i64;
}

pub trait PasteKeys {
    /// Whether synthetic key events will be delivered (Accessibility).
    fn can_paste(&self) -> bool;
    fn send_paste(&mut self) -> bool;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteOutcome {
    /// Pasted, and the previous pasteboard is back.
    Pasted,
    /// Pasted, and the text stays on the pasteboard (restore is off, or
    /// someone copied something in between and that wins).
    PastedKeptOnPasteboard,
    /// Not pasted: no Accessibility permission or paste is off. The text is
    /// on the pasteboard for ⌘V by hand.
    LeftOnPasteboard,
}

pub struct InsertOptions {
    pub paste: bool,
    pub restore: bool,
    /// How long the target app gets to read the pasteboard before it is
    /// restored. ⌘V is handled asynchronously; restoring too soon pastes
    /// the old contents.
    pub settle: Duration,
}

pub fn insert(
    text: &str,
    board: &mut dyn Pasteboard,
    keys: &mut dyn PasteKeys,
    opts: &InsertOptions,
    sleep: &mut dyn FnMut(Duration),
) -> PasteOutcome {
    let will_paste = opts.paste && keys.can_paste();
    let saved = (will_paste && opts.restore).then(|| board.snapshot());
    board.set_text(text);
    if !will_paste {
        return PasteOutcome::LeftOnPasteboard;
    }
    let ours = board.change_count();
    if !keys.send_paste() {
        return PasteOutcome::LeftOnPasteboard;
    }
    let Some(saved) = saved else {
        return PasteOutcome::PastedKeptOnPasteboard;
    };
    sleep(opts.settle);
    if board.change_count() != ours {
        return PasteOutcome::PastedKeptOnPasteboard;
    }
    board.restore(&saved);
    PasteOutcome::Pasted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeBoard {
        items: Snapshot,
        count: i64,
        /// Simulates another app copying while we wait.
        copy_during_wait: Option<String>,
        reads: u32,
    }

    impl FakeBoard {
        fn text(&self) -> Option<&str> {
            self.items.first()?.iter().find(|(t, _)| t == "public.utf8-plain-text").map(|(_, d)| std::str::from_utf8(d).unwrap())
        }
        fn write(&mut self, text: &str) {
            self.items = vec![vec![("public.utf8-plain-text".into(), text.as_bytes().to_vec())]];
            self.count += 1;
        }
    }

    impl Pasteboard for FakeBoard {
        fn snapshot(&mut self) -> Snapshot {
            self.items.clone()
        }
        fn set_text(&mut self, text: &str) {
            self.write(text);
        }
        fn restore(&mut self, snapshot: &Snapshot) {
            self.items = snapshot.clone();
            self.count += 1;
        }
        fn change_count(&mut self) -> i64 {
            // `insert` reads the count right after writing and again after
            // the wait; a pending copy lands in between.
            self.reads += 1;
            if self.reads == 2 {
                if let Some(text) = self.copy_during_wait.take() {
                    self.write(&text);
                }
            }
            self.count
        }
    }

    struct FakeKeys {
        trusted: bool,
        pasted: Vec<String>,
        works: bool,
    }

    impl PasteKeys for FakeKeys {
        fn can_paste(&self) -> bool {
            self.trusted
        }
        fn send_paste(&mut self) -> bool {
            self.pasted.push("cmd+v".into());
            self.works
        }
    }

    fn opts() -> InsertOptions {
        InsertOptions { paste: true, restore: true, settle: Duration::from_millis(250) }
    }

    fn board_with(text: &str) -> FakeBoard {
        let mut b = FakeBoard::default();
        b.write(text);
        b.items[0].push(("public.png".into(), vec![1, 2, 3]));
        b
    }

    #[test]
    fn pastes_then_puts_every_type_of_the_old_contents_back() {
        let mut board = board_with("antes");
        let before = board.items.clone();
        let mut keys = FakeKeys { trusted: true, pasted: vec![], works: true };
        let mut waited = Duration::ZERO;
        let out = insert("dictado", &mut board, &mut keys, &opts(), &mut |d| waited += d);
        assert_eq!(out, PasteOutcome::Pasted);
        assert_eq!(keys.pasted.len(), 1);
        assert_eq!(waited, Duration::from_millis(250));
        assert_eq!(board.items, before);
    }

    #[test]
    fn without_accessibility_the_text_stays_on_the_pasteboard() {
        let mut board = board_with("antes");
        let mut keys = FakeKeys { trusted: false, pasted: vec![], works: true };
        let out = insert("dictado", &mut board, &mut keys, &opts(), &mut |_| {});
        assert_eq!(out, PasteOutcome::LeftOnPasteboard);
        assert!(keys.pasted.is_empty());
        assert_eq!(board.text(), Some("dictado"));
    }

    #[test]
    fn a_failed_key_event_leaves_the_text_on_the_pasteboard() {
        let mut board = board_with("antes");
        let mut keys = FakeKeys { trusted: true, pasted: vec![], works: false };
        let out = insert("dictado", &mut board, &mut keys, &opts(), &mut |_| {});
        assert_eq!(out, PasteOutcome::LeftOnPasteboard);
        assert_eq!(board.text(), Some("dictado"));
    }

    #[test]
    fn a_copy_made_while_waiting_is_not_overwritten() {
        let mut board = board_with("antes");
        board.copy_during_wait = Some("copiado por el usuario".into());
        let mut keys = FakeKeys { trusted: true, pasted: vec![], works: true };
        let out = insert("dictado", &mut board, &mut keys, &opts(), &mut |_| {});
        assert_eq!(out, PasteOutcome::PastedKeptOnPasteboard);
        assert_eq!(board.text(), Some("copiado por el usuario"));
    }

    #[test]
    fn with_restore_off_the_dictation_stays_on_the_pasteboard() {
        let mut board = board_with("antes");
        let mut keys = FakeKeys { trusted: true, pasted: vec![], works: true };
        let o = InsertOptions { restore: false, ..opts() };
        let out = insert("dictado", &mut board, &mut keys, &o, &mut |_| panic!("no wait needed"));
        assert_eq!(out, PasteOutcome::PastedKeptOnPasteboard);
        assert_eq!(board.text(), Some("dictado"));
    }
}
