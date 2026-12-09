//! A `vte` handler that forwards everything to the emulator and keeps a copy of
//! the main screen while the alternate screen is up.
//!
//! alacritty keeps the main screen in a private grid during that time, and
//! swapping back is destructive, so the only way to seed it later is to copy it
//! at the moment the switch happens. Every `Handler` method is forwarded by hand:
//! the trait gives each a no-op default, so a missed one would compile and
//! silently drop input. `terminal::tests::hooked_matches_a_bare_term` guards that.

use super::listener::Listener;
use alacritty_terminal::Term;
use alacritty_terminal::grid::{Dimensions, Grid};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Cell;
use alacritty_terminal::vte::ansi::{
    Attr, CharsetIndex, ClearMode, CursorShape, CursorStyle, Handler, Hyperlink, KeyboardModes,
    KeyboardModesApplyBehavior, LineClearMode, Mode, ModifyOtherKeys, NamedPrivateMode,
    PrivateMode, Rgb, ScpCharPath, ScpUpdateMode, StandardCharset, TabulationClearMode,
};
use cursor_icon::CursorIcon;

pub(super) struct Hooked<'a> {
    pub term: &'a mut Term<Listener>,
    pub main: &'a mut Option<Grid<Cell>>,
    /// The scrolling region as `(first, last)` 0-based lines when not the whole screen.
    pub region: &'a mut Option<(usize, usize)>,
}

impl Handler for Hooked<'_> {
    fn set_title(&mut self, a0: Option<String>) {
        self.term.set_title(a0);
    }

    fn set_cursor_style(&mut self, a0: Option<CursorStyle>) {
        self.term.set_cursor_style(a0);
    }

    fn set_cursor_shape(&mut self, a0: CursorShape) {
        self.term.set_cursor_shape(a0);
    }

    fn input(&mut self, a0: char) {
        self.term.input(a0);
    }

    fn goto(&mut self, a0: i32, a1: usize) {
        self.term.goto(a0, a1);
    }

    fn goto_line(&mut self, a0: i32) {
        self.term.goto_line(a0);
    }

    fn goto_col(&mut self, a0: usize) {
        self.term.goto_col(a0);
    }

    fn insert_blank(&mut self, a0: usize) {
        self.term.insert_blank(a0);
    }

    fn move_up(&mut self, a0: usize) {
        self.term.move_up(a0);
    }

    fn move_down(&mut self, a0: usize) {
        self.term.move_down(a0);
    }

    fn identify_terminal(&mut self, a0: Option<char>) {
        self.term.identify_terminal(a0);
    }

    fn device_status(&mut self, a0: usize) {
        self.term.device_status(a0);
    }

    fn move_forward(&mut self, a0: usize) {
        self.term.move_forward(a0);
    }

    fn move_backward(&mut self, a0: usize) {
        self.term.move_backward(a0);
    }

    fn move_down_and_cr(&mut self, a0: usize) {
        self.term.move_down_and_cr(a0);
    }

    fn move_up_and_cr(&mut self, a0: usize) {
        self.term.move_up_and_cr(a0);
    }

    fn put_tab(&mut self, a0: u16) {
        self.term.put_tab(a0);
    }

    fn backspace(&mut self) {
        self.term.backspace();
    }

    fn carriage_return(&mut self) {
        self.term.carriage_return();
    }

    fn linefeed(&mut self) {
        self.term.linefeed();
    }

    fn bell(&mut self) {
        self.term.bell();
    }

    fn substitute(&mut self) {
        self.term.substitute();
    }

    fn newline(&mut self) {
        self.term.newline();
    }

    fn set_horizontal_tabstop(&mut self) {
        self.term.set_horizontal_tabstop();
    }

    fn scroll_up(&mut self, a0: usize) {
        self.term.scroll_up(a0);
    }

    fn scroll_down(&mut self, a0: usize) {
        self.term.scroll_down(a0);
    }

    fn insert_blank_lines(&mut self, a0: usize) {
        self.term.insert_blank_lines(a0);
    }

    fn delete_lines(&mut self, a0: usize) {
        self.term.delete_lines(a0);
    }

    fn erase_chars(&mut self, a0: usize) {
        self.term.erase_chars(a0);
    }

    fn delete_chars(&mut self, a0: usize) {
        self.term.delete_chars(a0);
    }

    fn move_backward_tabs(&mut self, a0: u16) {
        self.term.move_backward_tabs(a0);
    }

    fn move_forward_tabs(&mut self, a0: u16) {
        self.term.move_forward_tabs(a0);
    }

    fn save_cursor_position(&mut self) {
        self.term.save_cursor_position();
    }

    fn restore_cursor_position(&mut self) {
        self.term.restore_cursor_position();
    }

    fn clear_line(&mut self, a0: LineClearMode) {
        self.term.clear_line(a0);
    }

    fn clear_screen(&mut self, a0: ClearMode) {
        self.term.clear_screen(a0);
    }

    fn clear_tabs(&mut self, a0: TabulationClearMode) {
        self.term.clear_tabs(a0);
    }

    fn set_tabs(&mut self, a0: u16) {
        self.term.set_tabs(a0);
    }

    fn reset_state(&mut self) {
        self.term.reset_state();
        *self.main = None;
        *self.region = None;
    }

    fn reverse_index(&mut self) {
        self.term.reverse_index();
    }

    fn terminal_attribute(&mut self, a0: Attr) {
        self.term.terminal_attribute(a0);
    }

    fn set_mode(&mut self, a0: Mode) {
        self.term.set_mode(a0);
    }

    fn unset_mode(&mut self, a0: Mode) {
        self.term.unset_mode(a0);
    }

    fn report_mode(&mut self, a0: Mode) {
        self.term.report_mode(a0);
    }

    fn set_private_mode(&mut self, a0: PrivateMode) {
        if a0 == PrivateMode::Named(NamedPrivateMode::SwapScreenAndSetRestoreCursor)
            && !self.term.mode().contains(TermMode::ALT_SCREEN)
        {
            *self.main = Some(self.term.grid().clone());
        }
        self.term.set_private_mode(a0);
    }

    fn unset_private_mode(&mut self, a0: PrivateMode) {
        self.term.unset_private_mode(a0);
        if a0 == PrivateMode::Named(NamedPrivateMode::SwapScreenAndSetRestoreCursor) {
            *self.main = None;
        }
    }

    fn report_private_mode(&mut self, a0: PrivateMode) {
        self.term.report_private_mode(a0);
    }

    fn set_scrolling_region(&mut self, a0: usize, a1: Option<usize>) {
        // alacritty keeps the region private; mirror its validation to know what it kept.
        let rows = self.term.screen_lines();
        let bottom = a1.unwrap_or(rows);
        if a0 < bottom {
            let first = a0.saturating_sub(1).min(rows);
            let end = bottom.min(rows);
            *self.region = if first == 0 && end == rows {
                None
            } else {
                Some((first, end - 1))
            };
        }
        self.term.set_scrolling_region(a0, a1);
    }

    fn set_keypad_application_mode(&mut self) {
        self.term.set_keypad_application_mode();
    }

    fn unset_keypad_application_mode(&mut self) {
        self.term.unset_keypad_application_mode();
    }

    fn set_active_charset(&mut self, a0: CharsetIndex) {
        self.term.set_active_charset(a0);
    }

    fn configure_charset(&mut self, a0: CharsetIndex, a1: StandardCharset) {
        self.term.configure_charset(a0, a1);
    }

    fn set_color(&mut self, a0: usize, a1: Rgb) {
        self.term.set_color(a0, a1);
    }

    fn dynamic_color_sequence(&mut self, a0: String, a1: usize, a2: &str) {
        self.term.dynamic_color_sequence(a0, a1, a2);
    }

    fn reset_color(&mut self, a0: usize) {
        self.term.reset_color(a0);
    }

    fn clipboard_store(&mut self, a0: u8, a1: &[u8]) {
        self.term.clipboard_store(a0, a1);
    }

    fn clipboard_load(&mut self, a0: u8, a1: &str) {
        self.term.clipboard_load(a0, a1);
    }

    fn decaln(&mut self) {
        self.term.decaln();
    }

    fn push_title(&mut self) {
        self.term.push_title();
    }

    fn pop_title(&mut self) {
        self.term.pop_title();
    }

    fn text_area_size_pixels(&mut self) {
        self.term.text_area_size_pixels();
    }

    fn text_area_size_chars(&mut self) {
        self.term.text_area_size_chars();
    }

    fn set_hyperlink(&mut self, a0: Option<Hyperlink>) {
        self.term.set_hyperlink(a0);
    }

    fn set_mouse_cursor_icon(&mut self, a0: CursorIcon) {
        self.term.set_mouse_cursor_icon(a0);
    }

    fn report_keyboard_mode(&mut self) {
        self.term.report_keyboard_mode();
    }

    fn push_keyboard_mode(&mut self, a0: KeyboardModes) {
        self.term.push_keyboard_mode(a0);
    }

    fn pop_keyboard_modes(&mut self, a0: u16) {
        self.term.pop_keyboard_modes(a0);
    }

    fn set_keyboard_mode(&mut self, a0: KeyboardModes, a1: KeyboardModesApplyBehavior) {
        self.term.set_keyboard_mode(a0, a1);
    }

    fn set_modify_other_keys(&mut self, a0: ModifyOtherKeys) {
        self.term.set_modify_other_keys(a0);
    }

    fn report_modify_other_keys(&mut self) {
        self.term.report_modify_other_keys();
    }

    fn set_scp(&mut self, a0: ScpCharPath, a1: ScpUpdateMode) {
        self.term.set_scp(a0, a1);
    }
}
