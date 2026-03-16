#![no_std]
#![feature(alloc_error_handler)]

use miden::*;

const VERSION_INDEX: usize = 0;
const KIND_INDEX: usize = 1;
const THREAD_START_INDEX: usize = 2;
const PARENT_START_INDEX: usize = 6;
const RECIPIENT_SUFFIX_INDEX: usize = 10;
const RECIPIENT_PREFIX_INDEX: usize = 11;
const BODY_LEN_INDEX: usize = 12;

#[note]
struct MessengerNote;

#[note]
impl MessengerNote {
    #[note_script]
    fn run(self, _arg: Word) {
        let inputs = active_note::get_inputs();

        assert!(inputs.len() > BODY_LEN_INDEX, "messenger note inputs missing");
        assert_eq(inputs[VERSION_INDEX], felt!(1));
        assert!(inputs[KIND_INDEX] == felt!(0) || inputs[KIND_INDEX] == felt!(1));

        let _thread_id = Word::from([
            inputs[THREAD_START_INDEX],
            inputs[THREAD_START_INDEX + 1],
            inputs[THREAD_START_INDEX + 2],
            inputs[THREAD_START_INDEX + 3],
        ]);

        let _parent_message_id = Word::from([
            inputs[PARENT_START_INDEX],
            inputs[PARENT_START_INDEX + 1],
            inputs[PARENT_START_INDEX + 2],
            inputs[PARENT_START_INDEX + 3],
        ]);

        let body_len = inputs[BODY_LEN_INDEX].as_u64() as usize;
        assert!(inputs.len() == BODY_LEN_INDEX + 1 + body_len);

        let consumer = active_account::get_id();
        assert_eq(consumer.suffix, inputs[RECIPIENT_SUFFIX_INDEX]);
        assert_eq(consumer.prefix, inputs[RECIPIENT_PREFIX_INDEX]);
    }
}
