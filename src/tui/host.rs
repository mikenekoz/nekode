//! 显示 nekode 的那个终端：它会什么，中间隔没隔着 tmux。

use super::probe::{self, TerminalCapabilities};
use super::terminal_guard::KeyboardProtocol;
use super::tmux::TmuxLink;
use crate::core::color::TerminalPalette;
use crate::core::escape::ImageTransport;
use std::time::Instant;

pub struct HostTerminal {
    pub capabilities: TerminalCapabilities,
    pub keyboard: KeyboardProtocol,
    /// 丢弃时会还原对 tmux 的改动，要等图片都清掉之后。
    tmux: Option<TmuxLink>,
}

impl HostTerminal {
    /// 要求已进入 raw mode。`asks` 为假时不向终端提问，一律当它什么都不会。
    pub fn discover(asks: bool) -> Self {
        let tmux = TmuxLink::open();
        let status = tmux.as_ref().map(TmuxLink::status);
        let capabilities = match asks {
            true => probe::probe_terminal(status),
            false => TerminalCapabilities::default(),
        };
        Self {
            keyboard: probe::select_keyboard_protocol(&capabilities, status),
            capabilities,
            tmux,
        }
    }

    /// 能不能显示图片，以及怎么把图片送过去。
    pub fn images(&self) -> Option<ImageTransport> {
        let status = self.tmux.as_ref().map(TmuxLink::status);
        probe::select_image_transport(&self.capabilities, status)
    }

    /// 重新问一次配色。启动时没答过的终端不再问，否则会白等超时；等待期间收到的按键会被丢弃。
    pub fn ask_palette(&self) -> Option<TerminalPalette> {
        self.capabilities.palette.background?;
        let status = self.tmux.as_ref().map(TmuxLink::status);
        probe::probe_palette(status, self.keyboard)
    }

    pub fn on_input(&mut self) {
        if let Some(tmux) = &mut self.tmux {
            tmux.on_input(Instant::now());
        }
    }

    /// 外面的终端是不是换过了，主循环每一圈都要问。新终端里没有以前传过的图片，也可能根本不会显示图片。
    pub fn was_swapped(&mut self) -> bool {
        let poll = |tmux: &mut TmuxLink| tmux.poll(Instant::now());
        self.tmux.as_mut().is_some_and(poll)
    }
}
