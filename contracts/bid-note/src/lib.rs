#![no_std]
#![feature(alloc_error_handler)]

extern crate alloc;

use miden::*;

use crate::bindings::miden::auction_account::auction_account;

#[note]
struct BidNote;

#[note]
impl BidNote {
    #[note_script]
    fn run(self, _arg: Word) {
        let assets = active_note::get_assets();
        let sender = active_note::get_sender();

        // Add bid assets to auction vault via account procedure
        for asset in &assets {
            auction_account::receive_asset(
                asset.inner[0],
                asset.inner[1],
                asset.inner[2],
                asset.inner[3],
            );
        }

        // Extract bid amount from first asset
        let bid_amount = assets[0].inner[0];

        // Place the bid
        auction_account::place_bid(bid_amount, sender.prefix, sender.suffix);
    }
}
