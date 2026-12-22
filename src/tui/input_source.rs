//! 中文输入法开着时，普通模式里按的字母会先进输入法。所以离开插入模式就换成英文，回来再换回去。
//!
//! 只有 macOS 本机做得到：经 SSH 用的时候，输入法在另一台机器上。
//! 系统只对刚启动的程序说实话，一直开着的程序读到的是旧的，所以每次都让自己的一个子进程去换，
//! 大约 50 毫秒，在后台做。

use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread::JoinHandle;

/// 子进程的参数，后面跟着 [`ENGLISH`] 或者要换回去的输入法。
pub const FLAG: &str = "--input-source";
const ENGLISH: &str = "english";

/// 现在按的字母用来做什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Letters {
    Text,
    Commands,
}

#[derive(Debug)]
pub struct InputSource {
    works_here: bool,
    now: Option<Letters>,
    worker: Option<Worker>,
}

#[derive(Debug)]
struct Worker {
    wanted: Sender<Letters>,
    thread: JoinHandle<()>,
}

impl InputSource {
    pub fn new(is_remote: bool) -> Self {
        Self {
            works_here: cfg!(target_os = "macos") && !is_remote,
            now: None,
            worker: None,
        }
    }

    /// 有变化就换。`None` 时不动，但回来之后要重新换一次：用户可能自己换过了。
    pub fn update(&mut self, letters: Option<Letters>) {
        if !self.works_here || std::mem::replace(&mut self.now, letters) == letters {
            return;
        }
        let Some(letters) = letters else {
            return;
        };
        // 没有按过命令，就没有什么可以换回去。
        if self.worker.is_none() && letters == Letters::Text {
            return;
        }
        let worker = self.worker.get_or_insert_with(|| {
            let (wanted, rx) = channel();
            let thread = std::thread::spawn(move || follow(rx));
            Worker { wanted, thread }
        });
        let _ = worker.wanted.send(letters);
    }
}

/// 退出时用的输入法和来的时候一样。
impl Drop for InputSource {
    fn drop(&mut self) {
        if let Some(Worker { wanted, thread }) = self.worker.take() {
            let _ = wanted.send(Letters::Text);
            drop(wanted);
            let _ = thread.join();
        }
    }
}

/// 一个接一个地换；来不及换的只做最后一个。
fn follow(wanted: Receiver<Letters>) {
    let mut before = None;
    while let Ok(first) = wanted.recv() {
        let letters = wanted.try_iter().last().unwrap_or(first);
        before = switch_for(letters, before, switch);
    }
}

/// `before` 是打字用的输入法，已经换回去或者没有换过就没有；返回换完之后的。
/// `switch` 换到指定的输入法，返回原来那个打字用的。
fn switch_for(
    letters: Letters,
    before: Option<String>,
    switch: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    match letters {
        Letters::Commands => switch(ENGLISH).or(before),
        Letters::Text => {
            switch(&before?);
            None
        }
    }
}

/// 让子进程去换。原来就是英文时返回 `None`。
fn switch(source: &str) -> Option<String> {
    let mut command = Command::new(std::env::current_exe().ok()?);
    command.args([FLAG, source]);
    command.stdin(Stdio::null()).stderr(Stdio::null());
    let output = command.output().ok()?;
    let before = String::from_utf8(output.stdout).ok()?;
    let before = before.trim();
    (!before.is_empty()).then(|| before.to_string())
}

/// 子进程里做的事：换到 `source`。换成英文时，把原来的打印出来。
pub fn run_switch(source: &str) {
    #[cfg(target_os = "macos")]
    if let Some(before) = macos::switch_to(source) {
        println!("{before}");
    }
    #[cfg(not(target_os = "macos"))]
    let _ = source;
}

#[cfg(target_os = "macos")]
mod macos {
    use super::ENGLISH;
    use std::ffi::{c_char, c_long, c_void, CStr};

    type Object = *const c_void;
    const UTF8: u32 = 0x0800_0100;

    /// 系统的 Carbon 库。只有子进程用得到，所以到用的时候才打开，不拖慢平时的启动。
    struct Carbon(*mut c_void);

    impl Carbon {
        fn open() -> Option<Self> {
            let path = c"/System/Library/Frameworks/Carbon.framework/Carbon";
            // SAFETY: 路径是有效的 C 字符串。
            let library = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_LAZY) };
            (!library.is_null()).then_some(Self(library))
        }

        fn symbol(&self, name: &CStr) -> Option<*mut c_void> {
            // SAFETY: 库一直开着，名字是有效的 C 字符串。
            let symbol = unsafe { libc::dlsym(self.0, name.as_ptr()) };
            (!symbol.is_null()).then_some(symbol)
        }
    }

    /// 换到 `source`；换成英文时返回原来的输入法，原来就是英文则不用换。
    pub fn switch_to(source: &str) -> Option<String> {
        let carbon = Carbon::open()?;
        // SAFETY: 每个函数的参数和返回类型都照着系统的头文件写。返回的对象没有释放，
        // 进程马上就结束了。
        unsafe {
            type Copy = unsafe extern "C" fn() -> Object;
            type Property = unsafe extern "C" fn(Object, Object) -> Object;
            type List = unsafe extern "C" fn(Object, u8) -> Object;
            type Select = unsafe extern "C" fn(Object) -> i32;
            type IsTrue = unsafe extern "C" fn(Object) -> u8;
            type Count = unsafe extern "C" fn(Object) -> c_long;
            type At = unsafe extern "C" fn(Object, c_long) -> Object;
            type Text = unsafe extern "C" fn(Object, *mut c_char, c_long, u32) -> u8;
            use std::mem::transmute;

            let current: Copy = transmute(carbon.symbol(c"TISCopyCurrentKeyboardInputSource")?);
            let english: Copy =
                transmute(carbon.symbol(c"TISCopyCurrentASCIICapableKeyboardInputSource")?);
            let property: Property = transmute(carbon.symbol(c"TISGetInputSourceProperty")?);
            let list: List = transmute(carbon.symbol(c"TISCreateInputSourceList")?);
            let select: Select = transmute(carbon.symbol(c"TISSelectInputSource")?);
            let is_true: IsTrue = transmute(carbon.symbol(c"CFBooleanGetValue")?);
            let count: Count = transmute(carbon.symbol(c"CFArrayGetCount")?);
            let at: At = transmute(carbon.symbol(c"CFArrayGetValueAtIndex")?);
            let text: Text = transmute(carbon.symbol(c"CFStringGetCString")?);
            let id_key = *(carbon.symbol(c"kTISPropertyInputSourceID")? as *const Object);
            let english_key =
                *(carbon.symbol(c"kTISPropertyInputSourceIsASCIICapable")? as *const Object);

            let id_of = |source: Object| {
                let id = property(source, id_key);
                let mut buffer = [0 as c_char; 256];
                let fits = !id.is_null() && text(id, buffer.as_mut_ptr(), 256, UTF8) != 0;
                fits.then(|| {
                    CStr::from_ptr(buffer.as_ptr())
                        .to_string_lossy()
                        .into_owned()
                })
            };

            if source == ENGLISH {
                let before = current();
                if before.is_null() {
                    return None;
                }
                let is_english = property(before, english_key);
                if !is_english.is_null() && is_true(is_english) != 0 {
                    return None;
                }
                let before = id_of(before);
                let english = english();
                if !english.is_null() {
                    select(english);
                }
                return before;
            }

            let sources = list(std::ptr::null(), 0);
            if sources.is_null() {
                return None;
            }
            let mut sources = (0..count(sources)).map(|index| at(sources, index));
            if let Some(found) = sources.find(|found| id_of(*found).as_deref() == Some(source)) {
                select(found);
            }
            None
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/tui/input_source.rs"]
mod tests;
