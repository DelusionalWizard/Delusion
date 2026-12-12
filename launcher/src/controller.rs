use std::ffi::{CStr, c_void};
use std::io;
use std::path::Path;

use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
    LoadLibraryExW,
};
use windows::core::{HSTRING, PCSTR};

use crate::controller_bindings::{Button, Family, Profiles};

pub struct Page {
    pub family: Family,
    pub edited: Profiles,
    saved: Profiles,
    pub error: Option<String>,
    pub capture: Option<Capture>,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            family: Family::Xbox,
            edited: Profiles::default(),
            saved: Profiles::default(),
            error: None,
            capture: None,
        }
    }
}

impl Page {
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => match Profiles::parse(&text) {
                Ok(edited) => Self {
                    saved: edited.clone(),
                    edited,
                    ..Self::default()
                },
                Err(error) => Self {
                    error: Some(error),
                    ..Self::default()
                },
            },
            Err(err) if err.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(err) => Self {
                error: Some(err.to_string()),
                ..Self::default()
            },
        }
    }

    pub fn dirty(&self) -> bool {
        self.error.is_some() || self.edited != self.saved
    }

    pub fn save(&mut self, path: &Path) -> io::Result<()> {
        let tmp = path.with_extension("ini.tmp");
        std::fs::write(&tmp, self.edited.text())?;
        std::fs::rename(&tmp, path)?;
        self.saved = self.edited.clone();
        self.error = None;
        Ok(())
    }
}

const SDL_INIT_GAMEPAD: u32 = 0x2000;
type Gamepad = *mut c_void;

struct Library(HMODULE);

impl Drop for Library {
    fn drop(&mut self) {
        let _ = unsafe { FreeLibrary(self.0) };
    }
}

impl Library {
    /// The DLL is kept loaded while any of its function pointers can be used.
    unsafe fn symbol<F: Copy>(&self, name: &CStr) -> Result<F, String> {
        let address = unsafe { GetProcAddress(self.0, PCSTR(name.as_ptr().cast())) }
            .ok_or_else(|| format!("SDL3 is missing {}.", name.to_string_lossy()))?;
        assert_eq!(std::mem::size_of::<F>(), std::mem::size_of_val(&address));
        Ok(unsafe { std::mem::transmute_copy(&address) })
    }
}

macro_rules! gamepad_api {
    ($($field:ident: $signature:ty = $name:expr),+ $(,)?) => {
        struct Sdl {
            _library: Library,
            $($field: $signature,)+
        }

        impl Sdl {
            fn load(path: &Path) -> Result<Self, String> {
                let path = std::path::absolute(path).map_err(|error| error.to_string())?;
                let name = HSTRING::from(path.as_os_str());
                let library = Library(unsafe {
                    LoadLibraryExW(&name, None, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS)
                }.map_err(|error| format!("Couldn't open {} ({error}).", path.display()))?);
                let api = Self {
                    $($field: unsafe { library.symbol($name)? },)+
                    _library: library,
                };
                unsafe {
                    (api.set_main_ready)();
                    (api.set_hint)(c"SDL_TIMER_RESOLUTION".as_ptr(), c"0".as_ptr());
                    (api.set_hint)(c"SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS".as_ptr(), c"1".as_ptr());
                }
                if !unsafe { (api.init)(SDL_INIT_GAMEPAD) } {
                    let error = unsafe { CStr::from_ptr((api.get_error)()) };
                    return Err(format!("Couldn't start controller input ({}).", error.to_string_lossy()));
                }
                unsafe {
                    (api.set_gamepad_events_enabled)(false);
                    (api.set_joystick_events_enabled)(false);
                }
                Ok(api)
            }
        }
    };
}

gamepad_api! {
    set_main_ready: unsafe extern "C" fn() = c"SDL_SetMainReady",
    set_hint: unsafe extern "C" fn(*const std::ffi::c_char, *const std::ffi::c_char) -> bool = c"SDL_SetHint",
    get_error: unsafe extern "C" fn() -> *const std::ffi::c_char = c"SDL_GetError",
    init: unsafe extern "C" fn(u32) -> bool = c"SDL_InitSubSystem",
    quit: unsafe extern "C" fn() = c"SDL_Quit",
    update: unsafe extern "C" fn() = c"SDL_UpdateGamepads",
    set_gamepad_events_enabled: unsafe extern "C" fn(bool) = c"SDL_SetGamepadEventsEnabled",
    set_joystick_events_enabled: unsafe extern "C" fn(bool) = c"SDL_SetJoystickEventsEnabled",
    list: unsafe extern "C" fn(*mut i32) -> *mut u32 = c"SDL_GetGamepads",
    free: unsafe extern "C" fn(*mut c_void) = c"SDL_free",
    open: unsafe extern "C" fn(u32) -> Gamepad = c"SDL_OpenGamepad",
    close: unsafe extern "C" fn(Gamepad) = c"SDL_CloseGamepad",
    connected: unsafe extern "C" fn(Gamepad) -> bool = c"SDL_GamepadConnected",
    kind: unsafe extern "C" fn(Gamepad) -> i32 = c"SDL_GetRealGamepadType",
    button: unsafe extern "C" fn(Gamepad, i32) -> bool = c"SDL_GetGamepadButton",
    axis: unsafe extern "C" fn(Gamepad, i32) -> i16 = c"SDL_GetGamepadAxis",
}

impl Sdl {
    fn open_family(&self, family: Family) -> Option<Gamepad> {
        let mut count = 0;
        unsafe {
            let ids = (self.list)(&mut count);
            if ids.is_null() {
                return None;
            }
            let found = std::slice::from_raw_parts(ids, count.max(0) as usize)
                .iter()
                .find_map(|&id| {
                    let pad = (self.open)(id);
                    if pad.is_null() {
                        None
                    } else if Family::sdl((self.kind)(pad)) == family {
                        Some(pad)
                    } else {
                        (self.close)(pad);
                        None
                    }
                });
            (self.free)(ids.cast());
            found
        }
    }
}

impl Drop for Sdl {
    fn drop(&mut self) {
        unsafe { (self.quit)() };
    }
}

pub struct Capture {
    sdl: Sdl,
    pad: Option<Gamepad>,
    ready: bool,
    pub target: Button,
}

impl Capture {
    pub fn open(path: &Path, target: Button) -> Result<Self, String> {
        Ok(Self {
            sdl: Sdl::load(path)?,
            pad: None,
            ready: false,
            target,
        })
    }

    pub fn message(&self) -> &'static str {
        if self.pad.is_none() {
            "Connect a controller that matches this profile. Esc cancels."
        } else if self.ready {
            "Press the button or trigger to assign. Esc cancels."
        } else {
            "Release held buttons and triggers. Esc cancels."
        }
    }

    pub fn poll(&mut self, family: Family) -> Option<Button> {
        unsafe { (self.sdl.update)() };
        if let Some(pad) = self.pad {
            if !unsafe { (self.sdl.connected)(pad) } {
                unsafe { (self.sdl.close)(pad) };
                self.pad = None;
                self.ready = false;
            }
        }
        if self.pad.is_none() {
            self.pad = self.sdl.open_family(family);
        }
        let pad = self.pad?;
        let pressed = Button::ALL.into_iter().find(|&button| unsafe {
            match button.sdl_button() {
                Some(index) => (self.sdl.button)(pad, index),
                None => {
                    let axis = if button == Button::LeftTrigger { 4 } else { 5 };
                    (self.sdl.axis)(pad, axis) >= 16_384
                }
            }
        });
        if pressed.is_none() {
            self.ready = true;
        }
        if self.ready { pressed } else { None }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        if let Some(pad) = self.pad {
            unsafe { (self.sdl.close)(pad) };
        }
    }
}
