#![no_std]
#![feature(alloc_error_handler)]

extern crate alloc;

use miden::*;

use crate::bindings::miden::auction_account::auction_account;

#[note]
struct FundNote;

#[note]
impl FundNote {
    #[note_script]
    fn run(self, _arg: Word) {
        let assets = active_note::get_assets();
        for asset in &assets {
            auction_account::receive_asset(
                asset.inner[0],
                asset.inner[1],
                asset.inner[2],
                asset.inner[3],
            );
        }
    }
}
