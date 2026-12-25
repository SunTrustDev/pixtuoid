//! The controlling-terminal query on a Windows console: [`super`]'s contract,
//! over console modes and input records where Unix has termios and `select`.

use std::fs::File;
use std::io::Write;
use std::os::windows::io::AsRawHandle;

use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
use windows_sys::Win32::System::Console::{
    CONSOLE_MODE, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT,
    ENABLE_PROCESSED_OUTPUT, ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING,
    FlushConsoleInputBuffer, GetConsoleMode, INPUT_RECORD, KEY_EVENT, ReadConsoleInputW,
    SetConsoleMode,
};
use windows_sys::Win32::System::Threading::WaitForSingleObject;

use super::{QUERY_TIMEOUT, TTY_READ_CHUNK};

/// The console's input buffer and its active screen, whatever the standard
/// handles are redirected to
/// (<https://learn.microsoft.com/en-us/windows/console/console-handles>).
const INPUT: &str = "CONIN$";
const OUTPUT: &str = "CONOUT$";

/// Read and write both: setting a mode needs `GENERIC_WRITE` on the input
/// handle, reading it `GENERIC_READ` on the output one.
fn open(name: &str) -> Option<File> {
    File::options().read(true).write(true).open(name).ok()
}

/// Restores a console handle's saved mode when dropped, so no return leaves
/// the user's shell raw.
struct ModeRestore<'a> {
    console: &'a File,
    saved: CONSOLE_MODE,
}

impl<'a> ModeRestore<'a> {
    /// Put `console` in the mode `change` makes of its own.
    fn set(console: &'a File, change: impl FnOnce(CONSOLE_MODE) -> CONSOLE_MODE) -> Option<Self> {
        let mut saved = 0;
        // SAFETY: an open console handle and an owned out-parameter.
        if unsafe { GetConsoleMode(console.as_raw_handle(), &mut saved) } == 0 {
            return None;
        }
        // SAFETY: the same handle; a mode is plain bits.
        if unsafe { SetConsoleMode(console.as_raw_handle(), change(saved)) } == 0 {
            return None;
        }
        Some(Self { console, saved })
    }
}

impl Drop for ModeRestore<'_> {
    fn drop(&mut self) {
        // SAFETY: re-applying the mode read from this same handle.
        unsafe { SetConsoleMode(self.console.as_raw_handle(), self.saved) };
    }
}

pub(crate) fn query_tty(
    query: &[u8],
    cap: usize,
    on_reply: impl FnMut(&[u8]) -> bool,
) -> Option<bool> {
    let (input, output) = (open(INPUT)?, open(OUTPUT)?);
    let _input = ModeRestore::set(&input, |mode| {
        mode & !(ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT)
            | ENABLE_VIRTUAL_TERMINAL_INPUT
    })?;
    let _output = ModeRestore::set(&output, |mode| {
        mode | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING
    })?;
    (&output).write_all(query).ok()?;
    Some(read_reply(&input, cap, on_reply))
}

/// Read the terminal's reply into `on_reply`, bounded by [`QUERY_TIMEOUT`] and
/// `cap`: `true` when `on_reply` reported it complete.
fn read_reply(input: &File, cap: usize, mut on_reply: impl FnMut(&[u8]) -> bool) -> bool {
    let start = std::time::Instant::now();
    let mut read_total = 0usize;
    let mut records = [INPUT_RECORD::default(); TTY_READ_CHUNK];
    let mut chunk = Vec::with_capacity(TTY_READ_CHUNK);
    loop {
        let Some(remaining) = QUERY_TIMEOUT
            .checked_sub(start.elapsed())
            .and_then(|left| u32::try_from(left.as_millis()).ok())
            .filter(|&ms| ms > 0)
        else {
            return false;
        };
        // SAFETY: an open console input handle, signalled while it holds records.
        if unsafe { WaitForSingleObject(input.as_raw_handle(), remaining) } != WAIT_OBJECT_0 {
            return false;
        }
        let mut read = 0;
        // Records, not `ReadFile`: a focus or resize record signals the handle
        // too, and `ReadFile` would then block past the budget for a key.
        // SAFETY: the buffer holds as many records as it says.
        let ok = unsafe {
            ReadConsoleInputW(
                input.as_raw_handle(),
                records.as_mut_ptr(),
                records.len() as u32,
                &mut read,
            )
        };
        if ok == 0 {
            return false;
        }
        chunk.clear();
        records[..read as usize]
            .iter()
            .for_each(|record| push_typed(record, &mut chunk));
        if on_reply(&chunk) {
            return true;
        }
        read_total += chunk.len();
        if read_total > cap {
            return false;
        }
    }
}

/// Append the bytes `record` types: a reply is ASCII, one key press per byte,
/// or one per run of an equal byte
/// ([`wRepeatCount`](https://learn.microsoft.com/en-us/windows/console/key-event-record-str)).
fn push_typed(record: &INPUT_RECORD, chunk: &mut Vec<u8>) {
    if u32::from(record.EventType) != KEY_EVENT {
        return;
    }
    // SAFETY: `EventType` says the union holds a key event.
    let key = unsafe { record.Event.KeyEvent };
    // SAFETY: both of the character's readings are plain integers.
    let unit = unsafe { key.uChar.UnicodeChar };
    if let Ok(byte @ 1..=0x7f) = u8::try_from(unit)
        && key.bKeyDown != 0
    {
        chunk.extend(std::iter::repeat_n(byte, key.wRepeatCount.into()));
    }
}

/// Drop whatever the terminal sent that no query read, which raw-mode input
/// would take for keys.
pub(crate) fn discard_unread_replies() {
    // Unopenable, it took no query either: `query_tty` opens this same name.
    let Some(input) = open(INPUT) else {
        return;
    };
    // SAFETY: an open console input handle.
    if unsafe { FlushConsoleInputBuffer(input.as_raw_handle()) } == 0 {
        tracing::warn!(
            error = %std::io::Error::last_os_error(),
            "unread terminal replies not discarded"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Console::{
        FOCUS_EVENT, INPUT_RECORD_0, KEY_EVENT_RECORD, KEY_EVENT_RECORD_0,
    };

    fn key(unit: u16, down: bool, repeat: u16) -> INPUT_RECORD {
        INPUT_RECORD {
            EventType: KEY_EVENT as u16,
            Event: INPUT_RECORD_0 {
                KeyEvent: KEY_EVENT_RECORD {
                    bKeyDown: down.into(),
                    wRepeatCount: repeat,
                    uChar: KEY_EVENT_RECORD_0 { UnicodeChar: unit },
                    ..Default::default()
                },
            },
        }
    }

    #[test]
    fn a_reply_is_the_pressed_keys_bytes() {
        let focus = INPUT_RECORD {
            EventType: FOCUS_EVENT as u16,
            ..key(b'x'.into(), true, 1)
        };
        let records = [
            key(0x1b, true, 1),
            key(0x1b, false, 1),
            focus,
            key(b'['.into(), true, 1),
            key(b'2'.into(), true, 2),
            // Shift alone, and a character no reply carries.
            key(0, true, 1),
            key(0xe8, true, 1),
            key(b'c'.into(), true, 1),
        ];
        let mut chunk = Vec::new();
        records.iter().for_each(|r| push_typed(r, &mut chunk));
        assert_eq!(chunk, b"\x1b[22c");
    }
}
