#![no_std]
#![feature(alloc_error_handler)]

use miden::*;
use crate::bindings::miden::rps_game_account::rps_game_account;

#[note]
struct RpsResetNote;

#[note]
impl RpsResetNote {
    #[note_script]
    fn run(self, _arg: Word) {
        rps_game_account::reset_game();
    }
}
