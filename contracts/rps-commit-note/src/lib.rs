#![no_std]
#![feature(alloc_error_handler)]

use miden::*;
use crate::bindings::miden::rps_game_account::rps_game_account;

#[note]
struct RpsCommitNote;

#[note]
impl RpsCommitNote {
    #[note_script]
    fn run(self, _arg: Word) {
        let inputs = active_note::get_inputs();
        let player_prefix = inputs[0];
        let player_suffix = inputs[1];
        let commitment = Word::from([inputs[2], inputs[3], inputs[4], inputs[5]]);
        rps_game_account::commit_move(player_prefix, player_suffix, commitment);
    }
}
