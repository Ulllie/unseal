//! mDNS via the system mDNSResponder (`dns_sd`, part of libSystem). No own socket on 5353.
use std::{
    ffi::CString,
    net::IpAddr,
    os::raw::{c_char, c_int, c_void},
    ptr,
};

use unseal_platform::{Discovery, PlatformError};

type DNSServiceRef = *mut c_void;
type DNSRecordRef = *mut c_void;
/// The name is random, so nobody else has it: no probing, which would take most of a second.
const FLAGS_KNOWN_UNIQUE: u32 = 0x800;
const TYPE_A: u16 = 1;
const TYPE_AAAA: u16 = 28;
const CLASS_IN: u16 = 1;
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
    fn DNSServiceCreateConnection(sd_ref: *mut DNSServiceRef) -> c_int;
    fn DNSServiceRegisterRecord(
        sd_ref: DNSServiceRef,
        record: *mut DNSRecordRef,
        flags: u32,
        interface_index: u32,
        fullname: *const c_char,
        rrtype: u16,
        rrclass: u16,
        rdlen: u16,
        rdata: *const c_void,
        ttl: u32,
        callback: extern "C" fn(DNSServiceRef, DNSRecordRef, u32, c_int, *mut c_void),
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

extern "C" fn record_registered(_: DNSServiceRef, _: DNSRecordRef, _: u32, _: c_int, _: *mut c_void) {}

/// A random host name with the addresses of this Mac. Without it the service would point to the Mac's own
/// name, which often contains the name of its owner.
fn random_host() -> Result<(CString, Registration), PlatformError> {
    let fail = |what: &str, rc: c_int| PlatformError::Unavailable(format!("{what} failed ({rc})"));
    let mut id = [0u8; 8];
    getrandom::getrandom(&mut id).map_err(|e| PlatformError::Other(e.to_string()))?;
    let host = CString::new(format!("{}.local.", id.map(|b| format!("{b:02x}")).concat())).unwrap();
    let mut conn: DNSServiceRef = ptr::null_mut();
    // SAFETY: out pointer to a local; the result is checked.
    let rc = unsafe { DNSServiceCreateConnection(&mut conn) };
    if rc != 0 {
        return Err(fail("DNSServiceCreateConnection", rc));
    }
    let conn = Registration(conn);
    let mut published = 0;
    for i in if_addrs::get_if_addrs().map_err(|e| PlatformError::Other(e.to_string()))? {
        let (rrtype, data) = match i.ip() {
            IpAddr::V4(a) if !a.is_loopback() => (TYPE_A, a.octets().to_vec()),
            IpAddr::V6(a) if a.is_unicast_link_local() || a.is_unique_local() => (TYPE_AAAA, a.octets().to_vec()),
            _ => continue,
        };
        let (Some(index), mut record) = (i.index, ptr::null_mut()) else { continue };
        // SAFETY: the daemon gets copies of `host` and `data`; the record lives as long as `conn`.
        let rc = unsafe {
            DNSServiceRegisterRecord(conn.0, &mut record, FLAGS_KNOWN_UNIQUE, index, host.as_ptr(), rrtype, CLASS_IN, data.len() as u16, data.as_ptr().cast(), 0, record_registered, ptr::null_mut())
        };
        if rc == 0 {
            published += 1;
        } else {
            tracing::debug!(interface = %i.name, rc, "address not published");
        }
    }
    if published == 0 {
        return Err(PlatformError::Unavailable("no local address to publish".into()));
    }
    Ok((host, conn))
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
        // Reaching the phone matters more than hiding the name of the Mac, so this is not fatal.
        let own = random_host().map_err(|e| tracing::warn!(error = %e, "announcing under the name of this Mac")).ok();
        let host = own.as_ref().map_or(ptr::null(), |(h, _)| h.as_ptr());
        let mut r: DNSServiceRef = ptr::null_mut();
        let rc = unsafe {
            DNSServiceRegister(&mut r, 0, 0, name.as_ptr(), ty.as_ptr(), ptr::null(), host, port.to_be(), rec.len() as u16, rec.as_ptr() as *const c_void, ptr::null(), ptr::null_mut())
        };
        if rc != 0 {
            return Err(PlatformError::Unavailable(format!("DNSServiceRegister failed ({rc})")));
        }
        tracing::info!(instance, port, "mDNS service _unseal._tcp registered");
        Ok(Box::new((Registration(r), own)))
    }
}
