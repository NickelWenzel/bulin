//! When the settings are written: one write at a time, and never over stored settings that
//! couldn't be read without backing those up.

use std::mem;

use iced::Task;

use super::storage;
use crate::core;

/// Writes the settings its parent holds. The parent hands each task's result to
/// [`Writer::saved`].
#[derive(Default)]
pub struct Writer {
    write: Write,
    /// Whether the stored settings couldn't be read and nothing replaced them yet.
    unreadable: bool,
}

#[derive(Default)]
enum Write {
    #[default]
    Idle,
    Saving,
    /// The settings changed during the write, so they need writing again.
    Stale,
}

impl Writer {
    /// A writer for stored settings that couldn't be read, which it backs up before replacing
    /// them.
    pub fn with_unreadable() -> Self {
        Self {
            write: Write::Idle,
            unreadable: true,
        }
    }

    /// Writes `settings`, or has them written again once the write in progress ends.
    pub fn save(&mut self, settings: &core::Settings) -> Task<Result<(), storage::Error>> {
        match self.write {
            Write::Idle => {
                self.write = Write::Saving;
                let unreadable = self.unreadable;
                let settings = settings.clone();
                Task::future(async move {
                    if unreadable {
                        storage::back_up()
                            .await
                            .map_err(|error| storage::Error::BackUp(Box::new(error)))?;
                    }
                    storage::save(settings).await
                })
            }
            Write::Saving | Write::Stale => {
                self.write = Write::Stale;
                Task::none()
            }
        }
    }

    /// Ends the write that gave `result`. If the settings changed during it, writes `settings`,
    /// even after a failure.
    pub fn saved(
        &mut self,
        result: &Result<(), storage::Error>,
        settings: &core::Settings,
    ) -> Task<Result<(), storage::Error>> {
        // Before a stale write starts, which would otherwise back up the new settings over the old.
        if result.is_ok() {
            self.unreadable = false;
        }

        match mem::take(&mut self.write) {
            Write::Stale => self.save(settings),
            Write::Idle | Write::Saving => Task::none(),
        }
    }

    #[cfg(test)]
    pub fn is_saving(&self) -> bool {
        matches!(self.write, Write::Saving | Write::Stale)
    }

    #[cfg(test)]
    pub fn is_stale(&self) -> bool {
        matches!(self.write, Write::Stale)
    }

    /// Whether the next write backs up the stored settings first.
    #[cfg(test)]
    pub fn backs_up(&self) -> bool {
        self.unreadable
    }
}

// Running a task of the writer would replace the user's own settings, so the tests only count
// its units.
#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::Arc;

    use super::*;

    fn failed() -> Result<(), storage::Error> {
        Err(storage::Error::Io(Arc::new(io::Error::other("disk full"))))
    }

    fn back_up_failed() -> Result<(), storage::Error> {
        failed().map_err(|error| storage::Error::BackUp(Box::new(error)))
    }

    #[test]
    fn a_change_starts_one_write() {
        let settings = core::Settings::default();
        let mut writer = Writer::default();

        assert_eq!(writer.save(&settings).units(), 1);
        assert!(writer.is_saving());

        assert_eq!(writer.saved(&Ok(()), &settings).units(), 0);
        assert!(!writer.is_saving());
    }

    #[test]
    fn changes_during_a_write_are_written_once_after_it() {
        for result in [Ok(()), failed(), back_up_failed()] {
            let settings = core::Settings::default();
            let mut writer = Writer::default();
            let _ = writer.save(&settings);

            assert_eq!(writer.save(&settings).units(), 0);
            assert_eq!(writer.save(&settings).units(), 0);
            assert!(writer.is_stale());

            assert_eq!(writer.saved(&result, &settings).units(), 1, "{result:?}");
            assert!(writer.is_saving());
            assert!(!writer.is_stale());

            assert_eq!(writer.saved(&Ok(()), &settings).units(), 0);
            assert!(!writer.is_saving());
        }
    }

    #[test]
    fn a_failed_write_waits_for_the_next_change() {
        let settings = core::Settings::default();
        let mut writer = Writer::default();
        let _ = writer.save(&settings);

        assert_eq!(writer.saved(&failed(), &settings).units(), 0);
        assert!(!writer.is_saving());

        assert_eq!(writer.save(&settings).units(), 1);
    }

    #[test]
    fn unreadable_settings_are_backed_up_until_a_write_succeeds() {
        let settings = core::Settings::default();
        let mut writer = Writer::with_unreadable();

        for result in [back_up_failed(), failed()] {
            assert_eq!(writer.save(&settings).units(), 1);
            assert_eq!(writer.saved(&result, &settings).units(), 0);
            assert!(writer.backs_up(), "{result:?}");
        }

        let _ = writer.save(&settings);
        let _ = writer.saved(&Ok(()), &settings);
        assert!(!writer.backs_up());
    }
}
