//! mDNS by the DNS client of Windows. No own socket on 5353.
use std::{
    ffi::c_void,
    sync::{Condvar, Mutex},
    time::Duration,
};

use unseal_platform::{Discovery, PlatformError};
use windows::{
    core::{HSTRING, PCWSTR},
    Win32::{
        Foundation::DNS_REQUEST_PENDING,
        NetworkManagement::Dns::{DnsServiceConstructInstance, DnsServiceDeRegister, DnsServiceFreeInstance, DnsServiceRegister, DNS_QUERY_REQUEST_VERSION1, DNS_SERVICE_INSTANCE, DNS_SERVICE_REGISTER_REQUEST},
    },
};

pub struct DnsSd;

/// One announcement. Windows works in the background and calls `finished` after registering and after
/// deregistering; until then the request and everything it points to must stay where it is.
struct Announcement {
    request: DNS_SERVICE_REGISTER_REQUEST,
    /// Result of the operation that was started last, once it is there.
    result: Mutex<Option<u32>>,
    changed: Condvar,
}

struct Registration(Option<Box<Announcement>>);
// SAFETY: the pointers inside lead to memory of this announcement, which only Windows reads.
unsafe impl Send for Registration {}

unsafe extern "system" fn finished(status: u32, context: *const c_void, instance: *const DNS_SERVICE_INSTANCE) {
    if !instance.is_null() {
        DnsServiceFreeInstance(instance);
    }
    let a = &*context.cast::<Announcement>();
    if status != 0 {
        tracing::warn!(status, "mDNS: Windows reports an error");
    }
    *a.result.lock().unwrap() = Some(status);
    a.changed.notify_all();
}

impl Announcement {
    fn wait(&self) -> Option<u32> {
        let g = self.result.lock().unwrap();
        *self.changed.wait_timeout_while(g, Duration::from_secs(10), |r| r.is_none()).unwrap().0
    }
}

impl Drop for Registration {
    /// Takes the announcement back. Windows needs a second or so for either step, so that happens elsewhere.
    fn drop(&mut self) {
        let Some(a) = self.0.take() else { return };
        let this = Registration(Some(a));
        std::thread::spawn(move || {
            let mut this = this;
            let a = this.0.take().unwrap();
            let registered = a.wait() == Some(0);
            if registered {
                *a.result.lock().unwrap() = None;
                // SAFETY: the same request as for registering, as Windows demands.
                let rc = unsafe { DnsServiceDeRegister(&a.request, None) };
                if rc != DNS_REQUEST_PENDING as u32 {
                    tracing::warn!(rc, "mDNS: not taken back");
                    *a.result.lock().unwrap() = Some(rc);
                }
            }
            if a.wait().is_none() {
                // Windows may still call back
                std::mem::forget(a);
                return;
            }
            // SAFETY: made by DnsServiceConstructInstance, and Windows is done with it.
            unsafe { DnsServiceFreeInstance(a.request.pServiceInstance) };
            tracing::debug!("mDNS registration removed");
        });
    }
}

impl Discovery for DnsSd {
    fn advertise(&self, instance: &str, port: u16, txt: &[(&str, &str)]) -> Result<Box<dyn Send>, PlatformError> {
        let computer = crate::computer_name().ok_or_else(|| PlatformError::Unavailable("this PC has no name".into()))?;
        let name = HSTRING::from(format!("{instance}._unseal._tcp.local"));
        let host = HSTRING::from(format!("{computer}.local"));
        let (keys, values): (Vec<HSTRING>, Vec<HSTRING>) = txt.iter().map(|(k, v)| (HSTRING::from(*k), HSTRING::from(*v))).unzip();
        let pointers = |l: &[HSTRING]| l.iter().map(|s| PCWSTR(s.as_ptr())).collect::<Vec<_>>();
        let (keys_p, values_p) = (pointers(&keys), pointers(&values));
        // SAFETY: Windows copies all strings into the instance.
        let service = unsafe { DnsServiceConstructInstance(&name, &host, None, None, port, 0, 0, txt.len() as u32, keys_p.as_ptr(), values_p.as_ptr()) };
        if service.is_null() {
            return Err(PlatformError::Unavailable("mDNS: no service instance".into()));
        }
        let mut a = Box::new(Announcement { request: DNS_SERVICE_REGISTER_REQUEST::default(), result: Mutex::new(None), changed: Condvar::new() });
        a.request = DNS_SERVICE_REGISTER_REQUEST {
            Version: DNS_QUERY_REQUEST_VERSION1.0 as u32,
            InterfaceIndex: 0, // all
            pServiceInstance: service,
            pRegisterCompletionCallback: Some(finished),
            pQueryContext: (&raw const *a).cast_mut().cast(),
            unicastEnabled: false.into(), // mDNS
            ..Default::default()
        };
        // SAFETY: the request is in the box, which lives until Windows has finished, see `drop`.
        let rc = unsafe { DnsServiceRegister(&a.request, None) };
        if rc != DNS_REQUEST_PENDING as u32 {
            unsafe { DnsServiceFreeInstance(service) };
            return Err(PlatformError::Unavailable(format!("mDNS: DnsServiceRegister failed ({rc})")));
        }
        tracing::info!(instance, port, "mDNS service _unseal._tcp announced");
        Ok(Box::new(Registration(Some(a))))
    }
}
