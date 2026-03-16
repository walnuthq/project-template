#![no_std]
#![feature(alloc_error_handler)]

use miden::*;

use crate::bindings::miden::auction_account::auction_account;

#[note]
struct FinalizeNote;

#[note]
impl FinalizeNote {
    /// Execute finalize note: reads serial_num from inputs, calls finalize on the auction account.
    /// Only succeeds after the auction deadline block has passed.
    #[note_script]
    fn run(self, _arg: Word) {
        let inputs = active_note::get_inputs();
        let serial_num = Word::from([inputs[0], inputs[1], inputs[2], inputs[3]]);
        auction_account::finalize(serial_num);
    }
}
