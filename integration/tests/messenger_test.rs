use integration::{
    helpers::{build_project_in_dir, create_testing_note_from_package, NoteCreationConfig},
    messenger::MessagePayload,
};
use miden_client::note::NoteTag;
use miden_testing::{Auth, MockChain};
use std::{path::PathBuf, sync::Arc};

#[tokio::test]
async fn messenger_note_rejects_wrong_recipient() -> anyhow::Result<()> {
    let mut builder = MockChain::builder();

    let sender = builder.add_existing_wallet(Auth::BasicAuth)?;
    let recipient = builder.add_existing_wallet(Auth::BasicAuth)?;
    let wrong_recipient = builder.add_existing_wallet(Auth::BasicAuth)?;

    let note_package = Arc::new(build_project_in_dir(
        messenger_contract_dir().as_path(),
        true,
    )?);

    let payload = MessagePayload::new_root(
        recipient.id(),
        "hello",
        miden_client::Word::from([
            miden_client::Felt::new(1),
            miden_client::Felt::new(2),
            miden_client::Felt::new(3),
            miden_client::Felt::new(4),
        ]),
    )?;

    let note = create_testing_note_from_package(
        note_package,
        sender.id(),
        NoteCreationConfig {
            tag: NoteTag::new(404),
            inputs: payload.encode(),
            ..Default::default()
        },
    )?;

    builder.add_output_note(miden_client::transaction::OutputNote::Full(note.clone()));
    let mock_chain = builder.build()?;

    let wrong_context = mock_chain
        .build_tx_context(wrong_recipient.id(), &[note.id()], &[])?
        .build()?;
    assert!(wrong_context.execute().await.is_err());

    let right_context = mock_chain
        .build_tx_context(recipient.id(), &[note.id()], &[])?
        .build()?;
    assert!(right_context.execute().await.is_ok());

    Ok(())
}

fn messenger_contract_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("contracts")
        .join("messenger-note")
}
