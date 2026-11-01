//! A Mac's (MB-577, MB-781): IOKit's power assertions (IOPMLib.h), the power source (IOPowerSources.h), Low Power
//! Mode (NSProcessInfo), and who else holds the Mac awake (IOPMCopyAssertionsByProcess, as `pmset -g assertions`).
//! None of it needs root.

use std::ffi::{c_char, c_void, CStr};

use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};

use super::{decide, Kind, REASON};

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    // IOPMLib.h: an IOReturn; the assertion's id (an IOPMAssertionID, uint32_t) out
    fn IOPMAssertionCreateWithName(kind: CFStringRef, level: u32, name: CFStringRef, id: *mut u32) -> i32;
    fn IOPMAssertionRelease(id: u32) -> i32;
    // a dictionary of each process's (a CFNumber pid) assertions, each a dictionary (AssertType, AssertName, …)
    fn IOPMCopyAssertionsByProcess(out: *mut CFDictionaryRef) -> i32;
    // IOPowerSources.h
    fn IOPSCopyPowerSourcesInfo() -> CFTypeRef;
    fn IOPSCopyPowerSourcesList(blob: CFTypeRef) -> CFArrayRef;
    fn IOPSGetPowerSourceDescription(blob: CFTypeRef, ps: CFTypeRef) -> CFDictionaryRef;
    fn IOPSGetProvidingPowerSourceType(blob: CFTypeRef) -> CFStringRef;
}

#[link(name = "Foundation", kind = "framework")]
extern "C" {}

#[link(name = "objc")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> *mut c_void;
    fn sel_registerName(name: *const c_char) -> *mut c_void;
    fn objc_msgSend();
}

/// kIOPMAssertionLevelOn
const LEVEL_ON: u32 = 255;
/// Assertion types that keep a Mac (or its display) from sleeping, as `pmset -g assertions` names them.
const KEEPS_AWAKE: [&str; 5] = [
    "PreventUserIdleSystemSleep",
    "PreventUserIdleDisplaySleep",
    "PreventSystemSleep",
    "NoIdleSleepAssertion",
    "NoDisplaySleepAssertion",
];

pub struct IoKit;

impl super::Power for IoKit {
    fn name(&self, kind: Kind) -> Option<&'static str> {
        Some(match kind {
            Kind::System => "PreventUserIdleSystemSleep",
            Kind::Display => "PreventUserIdleDisplaySleep",
        })
    }

    fn hold(&self, kind: Kind) -> Result<u64, String> {
        let kind = CFString::from_static_string(self.name(kind).unwrap_or_default());
        let name = CFString::new(REASON);
        let mut id = 0u32;
        // SAFETY: two CFStrings that outlive the call, and an id to fill
        let r = unsafe {
            IOPMAssertionCreateWithName(kind.as_concrete_TypeRef(), LEVEL_ON, name.as_concrete_TypeRef(), &mut id)
        };
        if r == 0 {
            Ok(id as u64)
        } else {
            Err(format!("macOS refused the power assertion (IOReturn {r:#x})"))
        }
    }

    fn release(&self, id: u64) {
        // SAFETY: an id IOPMAssertionCreateWithName gave, released once
        let r = unsafe { IOPMAssertionRelease(id as u32) };
        if r != 0 {
            tracing::warn!("keep awake: letting go of power assertion {id} failed (IOReturn {r:#x})");
        }
    }

    fn source(&self) -> decide::Power {
        let (battery, percent) = battery();
        decide::Power { battery, percent, low_power: low_power() }
    }

    fn others(&self) -> Vec<String> {
        others()
    }

    fn hint(&self) -> Option<String> {
        Some(
            "a closed lid sleeps this Mac on battery whatever node.toml says: only an administrator can change that \
             (`sudo pmset disablesleep`, keep-awake's step 4)"
                .into(),
        )
    }
}

/// Whether the Mac runs on its battery, and the battery's charge left (none on a Mac without one).
fn battery() -> (bool, Option<u32>) {
    // SAFETY: the blob and list are Copy-rule CFTypes, wrapped so they're released; a description is Get-rule,
    // borrowed while the blob lives
    unsafe {
        let blob = IOPSCopyPowerSourcesInfo();
        if blob.is_null() {
            return (false, None);
        }
        let blob = CFType::wrap_under_create_rule(blob);
        let providing = IOPSGetProvidingPowerSourceType(blob.as_CFTypeRef());
        let on_battery = !providing.is_null()
            && CFString::wrap_under_get_rule(providing) == CFString::from_static_string("Battery Power");
        let list = IOPSCopyPowerSourcesList(blob.as_CFTypeRef());
        if list.is_null() {
            return (on_battery, None);
        }
        let list: CFArray<CFType> = CFArray::wrap_under_create_rule(list);
        for ps in list.iter() {
            let d = IOPSGetPowerSourceDescription(blob.as_CFTypeRef(), ps.as_CFTypeRef());
            if d.is_null() {
                continue;
            }
            let d: CFDictionary<CFString, CFType> = CFDictionary::wrap_under_get_rule(d);
            let number =
                |k: &str| d.find(CFString::new(k)).and_then(|v| v.downcast::<CFNumber>()).and_then(|n| n.to_i64());
            if let (Some(now), Some(most)) = (number("Current Capacity"), number("Max Capacity")) {
                if most > 0 {
                    return (on_battery, Some((now * 100 / most).clamp(0, 100) as u32));
                }
            }
        }
        (on_battery, None)
    }
}

/// Whether Low Power Mode is on: `[[NSProcessInfo processInfo] isLowPowerModeEnabled]` (macOS 12 and later).
fn low_power() -> bool {
    // SAFETY: the class and selectors are looked up by their C names; objc_msgSend is called through the type of
    // each method it sends (an object from processInfo, a BOOL from isLowPowerModeEnabled), and only when the
    // class answers to it
    unsafe {
        let class = objc_getClass(c"NSProcessInfo".as_ptr());
        if class.is_null() {
            return false;
        }
        let send_obj: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        let send_bool: extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i8 =
            std::mem::transmute(objc_msgSend as *const ());
        let send_is: extern "C" fn(*mut c_void, *mut c_void) -> i8 = std::mem::transmute(objc_msgSend as *const ());
        let info = send_obj(class, sel_registerName(c"processInfo".as_ptr()));
        if info.is_null() {
            return false;
        }
        let selector = sel_registerName(c"isLowPowerModeEnabled".as_ptr());
        if send_bool(info, sel_registerName(c"respondsToSelector:".as_ptr()), selector) == 0 {
            return false;
        }
        send_is(info, selector) != 0
    }
}

/// Who else holds this Mac awake: each other process's assertion that keeps it (or its display) from sleeping, as
/// `pmset -g assertions` lists it: `caffeinate: caffeinate command-line tool`.
fn others() -> Vec<String> {
    let me = std::process::id() as i64;
    let mut out = vec![];
    // SAFETY: the dictionary IOPMCopyAssertionsByProcess fills is Copy-rule, wrapped so it's released
    unsafe {
        let mut d: CFDictionaryRef = std::ptr::null();
        if IOPMCopyAssertionsByProcess(&mut d) != 0 || d.is_null() {
            return out;
        }
        let d: CFDictionary<CFNumber, CFArray<CFDictionary<CFString, CFType>>> =
            CFDictionary::wrap_under_create_rule(d);
        let (pids, lists) = d.get_keys_and_values();
        for (pid, list) in pids.into_iter().zip(lists) {
            let pid = CFNumber::wrap_under_get_rule(pid as _).to_i64().unwrap_or_default();
            if pid == me {
                continue;
            }
            let list: CFArray<CFDictionary<CFString, CFType>> = CFArray::wrap_under_get_rule(list as _);
            for a in list.iter() {
                let text =
                    |k: &str| a.find(CFString::new(k)).and_then(|v| v.downcast::<CFString>()).map(|s| s.to_string());
                let Some(kind) = text("AssertType") else { continue };
                if !KEEPS_AWAKE.contains(&kind.as_str()) {
                    continue;
                }
                let who = process(pid as i32).unwrap_or_else(|| format!("pid {pid}"));
                let line = match text("AssertName") {
                    Some(name) if !name.is_empty() => format!("{who}: {name}"),
                    _ => who,
                };
                if !out.contains(&line) {
                    out.push(line);
                }
            }
        }
    }
    out.sort();
    out
}

/// A process's name, by its pid.
fn process(pid: i32) -> Option<String> {
    let mut buf = [0u8; 256];
    // SAFETY: proc_name writes at most the buffer's size into it
    let n = unsafe { libc::proc_name(pid, buf.as_mut_ptr() as *mut c_void, buf.len() as u32) };
    if n <= 0 {
        return None;
    }
    CStr::from_bytes_until_nul(&buf).ok().map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.is_empty())
}
