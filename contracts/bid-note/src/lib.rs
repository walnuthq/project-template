#![no_std]
#![feature(alloc_error_handler)]

use miden::*;

use crate::bindings::miden::auction_account::auction_account;

#[note]
struct BidNote;

#[note]
impl BidNote {
    /// Execute bid note: reads serial_num from inputs, calls place_bid on the auction account.
    /// The note carries fungible tokens (the bid amount) as assets.
    #[note_script]
    fn run(self, _arg: Word) {
        let inputs = active_note::get_inputs();
        let serial_num = Word::from([inputs[0], inputs[1], inputs[2], inputs[3]]);
        auction_account::place_bid(serial_num);
    }
}
