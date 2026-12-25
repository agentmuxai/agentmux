// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Keeps the window open when Wayland gives it the keyboard before any key layout. **Remove with engine 160.**
//!
//! A compositor whose last key came from a virtual keyboard that is gone sends the window "you have the keyboard" and the state of
//! the modifier keys, and no layout. Chromium 156 then asks libxkbcommon about a keyboard state it does not have yet
//! (`XkbKeyboardLayoutEngine::UpdateModifiers`), and the library reads through the null pointer. Chromium 160 checks for the state
//! first and answers "no modifiers"; this gives 156 the same answer.
//!
//! The engine's library finds these three functions in the program before it looks in libxkbcommon (`build.rs` exports them). They
//! answer for a null pointer only. With a state, the call goes to the real library as it came.

use std::ffi::{c_void, CStr};
use std::sync::OnceLock;

type UpdateMask = unsafe extern "C" fn(*mut c_void, u32, u32, u32, u32, u32, u32) -> u32;
type GetKeymap = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type NumMods = unsafe extern "C" fn(*mut c_void) -> u32;

struct Real {
    update_mask: Option<UpdateMask>,
    get_keymap: Option<GetKeymap>,
    num_mods: Option<NumMods>,
}

/// libxkbcommon's own functions: the next ones after this program's, else the library's by its name. One that is found in neither
/// is answered for as if there were no state.
fn real() -> &'static Real {
    static REAL: OnceLock<Real> = OnceLock::new();
    REAL.get_or_init(|| {
        // SAFETY: the names end in a NUL, and each address that is not null is that of the function with that C signature.
        unsafe {
            let library = libc::dlopen(c"libxkbcommon.so.0".as_ptr(), libc::RTLD_LAZY | libc::RTLD_NOLOAD);
            let find = |name: &CStr| {
                let next = libc::dlsym(libc::RTLD_NEXT, name.as_ptr());
                if next.is_null() && !library.is_null() { libc::dlsym(library, name.as_ptr()) } else { next }
            };
            Real {
                update_mask: std::mem::transmute::<*mut c_void, Option<UpdateMask>>(find(c"xkb_state_update_mask")),
                get_keymap: std::mem::transmute::<*mut c_void, Option<GetKeymap>>(find(c"xkb_state_get_keymap")),
                num_mods: std::mem::transmute::<*mut c_void, Option<NumMods>>(find(c"xkb_keymap_num_mods")),
            }
        }
    })
}

/// `enum xkb_state_component xkb_state_update_mask(struct xkb_state *, ...)`: what changed; nothing without a state.
///
/// # Safety
/// As libxkbcommon's, but `state` may be null.
#[no_mangle]
pub unsafe extern "C" fn xkb_state_update_mask(state: *mut c_void, depressed: u32, latched: u32, locked: u32, depressed_layout: u32, latched_layout: u32, locked_layout: u32) -> u32 {
    match real().update_mask {
        Some(update_mask) if !state.is_null() => update_mask(state, depressed, latched, locked, depressed_layout, latched_layout, locked_layout),
        _ => 0,
    }
}

/// `struct xkb_keymap *xkb_state_get_keymap(struct xkb_state *)`: null without a state.
///
/// # Safety
/// As libxkbcommon's, but `state` may be null.
#[no_mangle]
pub unsafe extern "C" fn xkb_state_get_keymap(state: *mut c_void) -> *mut c_void {
    match real().get_keymap {
        Some(get_keymap) if !state.is_null() => get_keymap(state),
        _ => std::ptr::null_mut(),
    }
}

/// `xkb_mod_index_t xkb_keymap_num_mods(struct xkb_keymap *)`: no modifiers without a keymap.
///
/// # Safety
/// As libxkbcommon's, but `keymap` may be null.
#[no_mangle]
pub unsafe extern "C" fn xkb_keymap_num_mods(keymap: *mut c_void) -> u32 {
    match real().num_mods {
        Some(num_mods) if !keymap.is_null() => num_mods(keymap),
        _ => 0,
    }
}

/// Whether the engine's library gets these functions: the first one of the name in this process is this program's. It also keeps
/// them in the program, where nothing else calls them.
pub fn in_place() -> bool {
    let ours = [
        (c"xkb_state_update_mask", xkb_state_update_mask as *const c_void),
        (c"xkb_state_get_keymap", xkb_state_get_keymap as *const c_void),
        (c"xkb_keymap_num_mods", xkb_keymap_num_mods as *const c_void),
    ];
    // SAFETY: the names end in a NUL; the addresses are only compared.
    ours.iter().all(|(name, own)| unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) }.cast_const() == *own)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::null_mut;

    #[test]
    fn without_a_state_there_are_no_modifiers() {
        // The three calls Chromium 156 makes, in its order.
        unsafe {
            assert_eq!(xkb_state_update_mask(null_mut(), 1, 0, 0, 0, 0, 0), 0);
            let keymap = xkb_state_get_keymap(null_mut());
            assert!(keymap.is_null());
            assert_eq!(xkb_keymap_num_mods(keymap), 0);
        }
    }

    /// A keymap of its own, so that the test does not need the machine's keyboard files.
    const KEYMAP: &CStr = c"xkb_keymap {
        xkb_keycodes { minimum = 8; maximum = 255; <LFSH> = 50; <AC01> = 38; };
        xkb_types {
            virtual_modifiers NumLock;
            type \"ONE_LEVEL\" { modifiers = none; level_name[Level1] = \"Any\"; };
            type \"TWO_LEVEL\" { modifiers = Shift; map[Shift] = Level2; level_name[Level1] = \"Base\"; level_name[Level2] = \"Shift\"; };
        };
        xkb_compatibility { interpret Any + AnyOf(all) { action = SetMods(modifiers = modMapMods, clearLocks); }; };
        xkb_symbols { key <LFSH> { [ Shift_L ] }; key <AC01> { type = \"TWO_LEVEL\", [ a, A ] }; modifier_map Shift { <LFSH> }; };
    };";

    /// libxkbcommon itself, by its handle, to compare with.
    unsafe fn library(name: &CStr) -> *mut c_void {
        let library = libc::dlopen(c"libxkbcommon.so.0".as_ptr(), libc::RTLD_NOW);
        assert!(!library.is_null(), "the engine's library needs libxkbcommon, so it is here");
        let found = libc::dlsym(library, name.as_ptr());
        assert!(!found.is_null(), "{name:?}");
        found
    }

    #[test]
    fn with_a_state_the_real_library_answers() {
        type New = unsafe extern "C" fn(u32) -> *mut c_void;
        type FromString = unsafe extern "C" fn(*mut c_void, *const libc::c_char, u32, u32) -> *mut c_void;
        type OneSym = unsafe extern "C" fn(*mut c_void, u32) -> u32;
        unsafe {
            let context = std::mem::transmute::<*mut c_void, New>(library(c"xkb_context_new"))(1);
            let keymap = std::mem::transmute::<*mut c_void, FromString>(library(c"xkb_keymap_new_from_string"))(context, KEYMAP.as_ptr(), 1, 0);
            assert!(!keymap.is_null(), "the test's keymap compiles");
            let state = std::mem::transmute::<*mut c_void, GetKeymap>(library(c"xkb_state_new"))(keymap);
            let sym = std::mem::transmute::<*mut c_void, OneSym>(library(c"xkb_state_key_get_one_sym"));
            let theirs = std::mem::transmute::<*mut c_void, NumMods>(library(c"xkb_keymap_num_mods"));

            assert_eq!(xkb_state_get_keymap(state), keymap);
            assert_eq!(xkb_keymap_num_mods(keymap), theirs(keymap));
            assert!(xkb_keymap_num_mods(keymap) >= 8, "the real modifiers");
            assert_eq!(sym(state, 38), u32::from(b'a'));
            assert_ne!(xkb_state_update_mask(state, 1, 0, 0, 0, 0, 0), 0, "something changed");
            assert_eq!(sym(state, 38), u32::from(b'A'), "Shift reached the real state");
            assert_ne!(xkb_state_update_mask(state, 0, 0, 0, 0, 0, 0), 0);
            assert_eq!(sym(state, 38), u32::from(b'a'));
        }
    }
}
