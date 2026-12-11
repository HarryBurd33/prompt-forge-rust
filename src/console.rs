use std::{
    error::Error,
    fmt,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
        Arc,
    },
    thread,
    time::Duration,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Debug)]
pub struct Interrupted;

impl fmt::Display for Interrupted {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Interrupted.")
    }
}

impl Error for Interrupted {}

pub struct Interrupt(Arc<AtomicBool>);

impl Interrupt {
    pub fn install() -> Result<Self> {
        let interrupted = Arc::new(AtomicBool::new(false));
        let signal = Arc::clone(&interrupted);
        ctrlc::set_handler(move || signal.store(true, Ordering::Release))?;
        Ok(Self(interrupted))
    }

    pub fn check(&self) -> Result<()> {
        if self.0.load(Ordering::Acquire) {
            return Err(Interrupted.into());
        }
        Ok(())
    }

    pub fn wait<T: Send + 'static>(
        &self,
        worker_name: &str,
        operation: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T> {
        self.check()?;
        let (sender, receiver) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name(worker_name.into())
            .spawn(move || {
                let _ = sender.send(operation());
            })?;
        loop {
            match receiver.recv_timeout(Duration::from_millis(20)) {
                Ok(result) => {
                    self.check()?;
                    return Ok(result);
                }
                Err(RecvTimeoutError::Timeout) => self.check()?,
                Err(RecvTimeoutError::Disconnected) => {
                    self.check()?;
                    return Err(format!("{worker_name} terminated unexpectedly.").into());
                }
            }
        }
    }
}
