#![no_std]
#![feature(alloc_error_handler)]

use miden::*;
use crate::bindings::miden::rps_game_account::rps_game_account;

#[note]
struct RpsRevealNote;

#[note]
impl RpsRevealNote {
    #[note_script]
    fn run(self, _arg: Word) {
        let inputs = active_note::get_inputs();
        rps_game_account::reveal_move(inputs[0], inputs[1], inputs[2], inputs[3]);
    }
}
