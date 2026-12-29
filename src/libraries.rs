use std::ffi::{CStr, c_char};
use std::process;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{ERROR_MOD_NOT_FOUND, HANDLE, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_FLAGS, LOAD_LIBRARY_SEARCH_APPLICATION_DIR,
    LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_SYSTEM32, LOAD_LIBRARY_SEARCH_USER_DIRS,
    SetDefaultDllDirectories,
};
use windows_sys::core::{HRESULT, PCSTR, PCWSTR};

const SYSTEM_FOLDER: LOAD_LIBRARY_FLAGS =
    LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_USER_DIRS;
const WITH_PROGRAM_FOLDER: LOAD_LIBRARY_FLAGS =
    LOAD_LIBRARY_SEARCH_DEFAULT_DIRS | LOAD_LIBRARY_SEARCH_APPLICATION_DIR;
const MEDIA_LIBRARIES: [&CStr; 3] = [c"mf.dll", c"mfplat.dll", c"mfreadwrite.dll"];
const FAILURE_OF_WINDOWS: u32 = 0x8007_0000;
const CONFIGURATION_WORDS: usize = 40;

type LoadConfiguration = [u64; CONFIGURATION_WORDS];

#[used]
#[unsafe(export_name = "_load_config_used")]
static LOAD_CONFIGURATION: LoadConfiguration = {
    let mut words = [0; CONFIGURATION_WORDS];
    words[0] = size_of::<LoadConfiguration>() as u64;
    words
};

#[repr(C)]
struct DelayedLibrary {
    attributes: u32,
    name: u32,
    handle: u32,
    addresses: u32,
    functions: u32,
}

unsafe extern "system" {
    #[link_name = "__ImageBase"]
    static PROGRAM: u8;
    #[link_name = "__real_LoadLibraryExA"]
    fn load_library_by_bytes(name: PCSTR, file: HANDLE, flags: LOAD_LIBRARY_FLAGS) -> HMODULE;
    #[link_name = "__real_LoadLibraryExW"]
    fn load_library(name: PCWSTR, file: HANDLE, flags: LOAD_LIBRARY_FLAGS) -> HMODULE;
}

pub fn take_only_from_system_folder() {
    unsafe { SetDefaultDllDirectories(SYSTEM_FOLDER) };
}

const fn without_program_folder(flags: LOAD_LIBRARY_FLAGS) -> LOAD_LIBRARY_FLAGS {
    let is_near = flags & WITH_PROGRAM_FOLDER != 0;
    if is_near {
        flags & !WITH_PROGRAM_FOLDER | SYSTEM_FOLDER
    } else {
        flags
    }
}

#[unsafe(export_name = "__wrap_LoadLibraryExA")]
unsafe extern "system" fn load_past_program_folder_by_bytes(
    name: PCSTR,
    file: HANDLE,
    flags: LOAD_LIBRARY_FLAGS,
) -> HMODULE {
    unsafe { load_library_by_bytes(name, file, without_program_folder(flags)) }
}

#[unsafe(export_name = "__wrap_LoadLibraryExW")]
unsafe extern "system" fn load_past_program_folder(
    name: PCWSTR,
    file: HANDLE,
    flags: LOAD_LIBRARY_FLAGS,
) -> HMODULE {
    unsafe { load_library(name, file, without_program_folder(flags)) }
}

extern "system" fn answer_missing() -> HRESULT {
    (FAILURE_OF_WINDOWS | ERROR_MOD_NOT_FOUND) as HRESULT
}

#[unsafe(export_name = "__delayLoadHelper2")]
unsafe extern "system" fn load_delayed(library: &DelayedLibrary, address: *mut usize) -> usize {
    let program = &raw const PROGRAM;
    unsafe {
        let name = program.add(library.name as usize);
        let handle = load_library_by_bytes(name, null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        let addresses = program.add(library.addresses as usize).cast::<usize>();
        let index = address.offset_from_unsigned(addresses);
        let functions = program.add(library.functions as usize).cast::<usize>();
        let hint = program.add(*functions.add(index)).cast::<u16>();
        let function = CStr::from_ptr(hint.add(1).cast::<c_char>());
        let found = GetProcAddress(handle, function.as_ptr().cast());
        let Some(found) = found.filter(|_| !handle.is_null()) else {
            if MEDIA_LIBRARIES.contains(&CStr::from_ptr(name.cast())) {
                return answer_missing as extern "system" fn() -> HRESULT as usize;
            }
            process::abort();
        };
        *address = found as usize;
        found as usize
    }
}
