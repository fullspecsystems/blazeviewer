//! Give a blocking model request a cancellation point even when no tokens arrive.
//! Keep ureq's normal connector (including proxies, TLS and certificate checks).
//! Only retry idle reads on the *same* connection. Never retry an upload or a POST.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, DefaultConnector, NextTimeout, Transport,
};
use ureq::Error;

#[derive(Debug)]
pub(super) struct Cancellable(pub Arc<AtomicBool>);

impl Cancellable {
    fn check(&self) -> Result<(), Error> {
        if self.0.load(Ordering::Relaxed) {
            return Err(std::io::Error::from(std::io::ErrorKind::ConnectionAborted).into());
        }
        Ok(())
    }
}

impl Connector for Cancellable {
    type Out = Connection;

    fn connect(
        &self,
        details: &ConnectionDetails<'_>,
        chained: Option<()>,
    ) -> Result<Option<Connection>, Error> {
        self.check()?;
        let transport = DefaultConnector::default().connect(details, chained)?;
        Ok(transport.map(|inner| Connection {
            inner,
            cancel: Cancellable(self.0.clone()),
        }))
    }
}

#[derive(Debug)]
pub(super) struct Connection {
    inner: Box<dyn Transport>,
    cancel: Cancellable,
}

impl Transport for Connection {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.inner.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), Error> {
        self.cancel.check()?;
        self.inner.transmit_output(amount, timeout)
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, Error> {
        const POLL: Duration = Duration::from_millis(125);
        let start = Instant::now();
        loop {
            self.cancel.check()?;
            let left = timeout.after.saturating_sub(start.elapsed());
            if left.is_zero() {
                return Err(Error::Timeout(timeout.reason));
            }
            let slice = NextTimeout {
                after: left.min(POLL).into(),
                ..timeout
            };
            match self.inner.await_input(slice) {
                Err(Error::Timeout(_)) if left > POLL => continue,
                other => return other,
            }
        }
    }

    fn is_open(&mut self) -> bool {
        self.inner.is_open()
    }

    fn is_tls(&self) -> bool {
        self.inner.is_tls()
    }
}
