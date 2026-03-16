#![no_std]
#![feature(alloc_error_handler)]

use miden::*;

use crate::bindings::miden::auction_account::auction_account;

#[note]
struct SettleNote;

#[note]
impl SettleNote {
    #[note_script]
    fn run(self, _arg: Word) {
        auction_account::settle_auction();
    }
}
