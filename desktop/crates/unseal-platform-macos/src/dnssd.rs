//! mDNS via the system mDNSResponder (`dns_sd`, part of libSystem). No own socket on 5353.
use std::{ffi::CString, os::raw::{c_char, c_int, c_void}, ptr};

use unseal_platform::{Discovery, PlatformError};

type DNSServiceRef = *mut c_void;
extern "C" {
    fn DNSServiceRegister(
        sd_ref: *mut DNSServiceRef,
        flags: u32,
        interface_index: u32,
        name: *const c_char,
        reg_type: *const c_char,
        domain: *const c_char,
        host: *const c_char,
        port: u16, // network byte order
        txt_len: u16,
        txt_record: *const c_void,
        callback: *const c_void,
        context: *mut c_void,
    ) -> c_int;
    fn DNSServiceRefDeallocate(sd_ref: DNSServiceRef);
}

struct Registration(DNSServiceRef);
unsafe impl Send for Registration {}
impl Drop for Registration {
    fn drop(&mut self) {
        unsafe { DNSServiceRefDeallocate(self.0) };
        tracing::debug!("mDNS registration removed");
    }
}

pub struct DnsSd;

impl Discovery for DnsSd {
    fn advertise(&self, instance: &str, port: u16, txt: &[(&str, &str)]) -> Result<Box<dyn Send>, PlatformError> {
        let mut rec = Vec::new();
        for (k, v) in txt {
            let kv = format!("{k}={v}");
            if kv.len() > 255 {
                return Err(PlatformError::Other("txt entry too long".into()));
            }
            rec.push(kv.len() as u8);
            rec.extend_from_slice(kv.as_bytes());
        }
        let name = CString::new(instance).map_err(|e| PlatformError::Other(e.to_string()))?;
        let ty = CString::new("_unseal._tcp").unwrap();
        let mut r: DNSServiceRef = ptr::null_mut();
        let rc = unsafe {
            DNSServiceRegister(&mut r, 0, 0, name.as_ptr(), ty.as_ptr(), ptr::null(), ptr::null(), port.to_be(), rec.len() as u16, rec.as_ptr() as *const c_void, ptr::null(), ptr::null_mut())
        };
        if rc != 0 {
            return Err(PlatformError::Unavailable(format!("DNSServiceRegister failed ({rc})")));
        }
        tracing::info!(instance, port, "mDNS service _unseal._tcp registered");
        Ok(Box::new(Registration(r)))
    }
}
