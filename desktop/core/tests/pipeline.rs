use serde_json::json;
use talkam_core::{command, dictate, Cleanup, CommandInput, DictationInput, Dictionary, SavedCommand, Model, Plotweaver, Snippet, Style, WriteIn};
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn plotweaver(server: &MockServer, text: &str, main: &str, languages: &[&str]) -> Plotweaver {
    Mock::given(method("POST"))
        .and(path("/v1/transcriptions"))
        .and(header("X-API-Key", "pw-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "text": text,
            "detected_language": main,
            "languages_detected": languages,
        })))
        .mount(server)
        .await;
    Plotweaver::with_base_url("pw-key", format!("{}/v1", server.uri())).unwrap()
}

async fn translations(server: &MockServer, from: &str, to: &str, reply: &str) {
    Mock::given(method("POST"))
        .and(path("/v1/translations"))
        .and(body_string_contains(format!("\"source_language\":\"{from}\"")))
        .and(body_string_contains(format!("\"target_language\":\"{to}\"")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "translated_text": reply })))
        .mount(server)
        .await;
}

fn anthropic(server: &MockServer) -> Model {
    Model::from_settings("anthropic", "sk-test", "", &format!("{}/v1", server.uri()))
}

async fn anthropic_replies(server: &MockServer, must_contain: &str, reply: &str) {
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(header("x-api-key", "sk-test"))
        .and(body_string_contains(must_contain))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "content": [{ "type": "text", "text": reply }],
        })))
        .mount(server)
        .await;
}

fn input(write_in: WriteIn) -> DictationInput {
    DictationInput { audio: vec![0; 100], heard: None, write_in, dictionary: vec!["Adaeze".to_string()].into(), snippets: vec![], style: Style::Casual, cleanup: Cleanup::Clean }
}

fn spoken(selection: Option<String>) -> CommandInput {
    CommandInput { audio: vec![0; 100], selection, ..CommandInput::default() }
}

#[tokio::test]
async fn keeps_the_mix_as_spoken() {
    let server = MockServer::start().await;
    let pw = plotweaver(&server, "ehm abeg send am to adaeze ẹ jọ̀ọ́", "pcm", &["pcm", "yo"]).await;
    anthropic_replies(&server, "Do not translate", "Abeg, send am to Adaeze. Ẹ jọ̀ọ́.").await;

    let result = dictate(input(WriteIn::Spoken), &pw, &anthropic(&server)).await.unwrap();
    assert_eq!(result.text, "Abeg, send am to Adaeze. Ẹ jọ̀ọ́.");
    assert_eq!(result.languages, vec!["pcm", "yo"]);
}

#[tokio::test]
async fn uses_plotweaver_translation_as_a_guide_for_english() {
    let server = MockServer::start().await;
    let pw = plotweaver(&server, "ẹ jọ̀ọ́ send the invoice", "yo", &["yo", "en"]).await;
    translations(&server, "yo", "en", "Please send the invoice").await;
    anthropic_replies(&server, "machine_translation", "Please send the invoice.").await;

    let result = dictate(input(WriteIn::En), &pw, &anthropic(&server)).await.unwrap();
    assert_eq!(result.text, "Please send the invoice.");
}

#[tokio::test]
async fn reaches_hausa_through_clean_english() {
    let server = MockServer::start().await;
    let pw = plotweaver(&server, "abeg call me", "pcm", &["pcm"]).await;
    translations(&server, "pcm", "en", "Please call me").await;
    anthropic_replies(&server, "clear English", "Please call me.").await;
    translations(&server, "en", "ha", "Don Allah ka kira ni.").await;

    let result = dictate(input(WriteIn::Ha), &pw, &anthropic(&server)).await.unwrap();
    assert_eq!(result.text, "Don Allah ka kira ni.");
}

#[tokio::test]
async fn types_a_snippet_without_a_model() {
    let server = MockServer::start().await;
    let pw = plotweaver(&server, "My account details.", "en", &["en"]).await;
    let mut request = input(WriteIn::Spoken);
    request.snippets = vec![Snippet { trigger: "my account details".into(), text: "GTBank 0123456789".into(), rich: false }];

    let result = dictate(request, &pw, &anthropic(&server)).await.unwrap();
    assert_eq!(result.text, "GTBank 0123456789");
    assert_eq!(result.snippet.as_deref(), Some("my account details"));
}

#[tokio::test]
async fn pastes_what_plotweaver_heard_with_no_model() {
    let server = MockServer::start().await;
    let pw = plotweaver(&server, "I don reach house.", "pcm", &["pcm"]).await;
    let result = dictate(input(WriteIn::Spoken), &pw, &Model::None).await.unwrap();
    assert_eq!(result.text, "I don reach house.");
}

#[tokio::test]
async fn works_with_openai_compatible_providers() {
    let server = MockServer::start().await;
    let pw = plotweaver(&server, "abeg come", "pcm", &["pcm"]).await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(header("authorization", "Bearer or-key"))
        .and(body_string_contains("\"model\":\"some/model\""))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{ "message": { "content": "Abeg, come." } }],
        })))
        .mount(&server)
        .await;
    let model = Model::from_settings("openrouter", "or-key", "some/model", &format!("{}/v1", server.uri()));

    let result = dictate(input(WriteIn::Spoken), &pw, &model).await.unwrap();
    assert_eq!(result.text, "Abeg, come.");
}

#[tokio::test]
async fn explains_a_rejected_key() {
    let server = MockServer::start().await;
    let pw = plotweaver(&server, "hello", "en", &["en"]).await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({ "error": { "message": "invalid x-api-key" } })))
        .mount(&server)
        .await;

    let error = dictate(input(WriteIn::Spoken), &pw, &anthropic(&server)).await.unwrap_err();
    assert_eq!(error.to_string(), "Anthropic: your key was not accepted. Check it in Settings.");
}

#[tokio::test]
async fn command_translates_the_selection_with_plotweaver() {
    let server = MockServer::start().await;
    let pw = plotweaver(&server, "translate am to Yorùbá", "pcm", &["pcm", "yo"]).await;
    anthropic_replies(&server, "selected_text", r#"{"translate_from":"en","translate_to":"yo","text":"Good morning"}"#).await;
    translations(&server, "en", "yo", "Ẹ kú àárọ̀").await;

    let result = command(spoken(Some("Good morning".into())), &pw, &anthropic(&server)).await.unwrap();
    assert_eq!(result.text, "Ẹ kú àárọ̀");
    assert_eq!(result.instruction, "translate am to Yorùbá");
}

#[tokio::test]
async fn command_rewrites_the_selection() {
    let server = MockServer::start().await;
    let pw = plotweaver(&server, "make it formal", "en", &["en"]).await;
    anthropic_replies(&server, "make it formal", r#"{"translate_from":null,"translate_to":null,"text":"Could you send it today?"}"#).await;

    let result = command(spoken(Some("send am today".into())), &pw, &anthropic(&server)).await.unwrap();
    assert_eq!(result.text, "Could you send it today?");
}

#[tokio::test]
async fn command_needs_a_model() {
    let server = MockServer::start().await;
    let pw = plotweaver(&server, "make it formal", "en", &["en"]).await;
    let error = command(spoken(None), &pw, &Model::None).await.unwrap_err();
    assert!(error.to_string().contains("needs a model"));
}

#[tokio::test]
async fn uses_a_live_transcript_without_transcribing_again() {
    let server = MockServer::start().await;
    let pw = Plotweaver::with_base_url("pw-key", format!("{}/v1", server.uri())).unwrap();
    anthropic_replies(&server, "Do not translate", "Abeg, come.").await;
    let mut request = input(WriteIn::Spoken);
    request.heard = Some(talkam_core::Transcript { text: "abeg come".into(), main: Some("pcm".into()), languages: vec!["pcm".into()] });

    let result = dictate(request, &pw, &anthropic(&server)).await.unwrap();
    assert_eq!(result.text, "Abeg, come.");
}

#[tokio::test]
async fn reads_english_aloud_in_yoruba() {
    let server = MockServer::start().await;
    let pw = Plotweaver::with_base_url("pw-key", format!("{}/v1", server.uri())).unwrap();
    translations(&server, "en", "yo", "Ẹ kú àárọ̀.").await;
    Mock::given(method("POST"))
        .and(path("/v1/speech"))
        .and(body_string_contains("\"language\":\"yo\""))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"RIFFwav".to_vec()))
        .mount(&server)
        .await;

    let mut clips = Vec::new();
    talkam_core::read_aloud("Good morning.", talkam_core::Language::Yo, &pw, |clip| clips.push(clip)).await.unwrap();
    assert_eq!(clips, vec![b"RIFFwav".to_vec()]);
}

#[tokio::test]
async fn sends_whatsapp_notes_as_ogg() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/transcriptions"))
        .and(body_string_contains("filename=\"note.ogg\""))
        .and(body_string_contains("audio/ogg"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "text": "I don reach", "detected_language": "pcm" })))
        .mount(&server)
        .await;
    let pw = Plotweaver::with_base_url("pw-key", format!("{}/v1", server.uri())).unwrap();
    let heard = pw.transcribe_file(vec![1, 2, 3], "note.opus", &Dictionary::default()).await.unwrap();
    assert_eq!(heard.text, "I don reach");
    assert_eq!(heard.languages, vec!["pcm"]);
}

fn document(body: &str) -> talkam_core::DocumentInput {
    talkam_core::DocumentInput {
        audio: vec![0; 100],
        heard: None,
        write_in: WriteIn::Spoken,
        dictionary: Dictionary::default(),
        snippets: vec![],
        style: Style::Draft,
        title: String::new(),
        body: body.into(),
    }
}

#[tokio::test]
async fn a_spoken_title_names_the_document_instead_of_being_written() {
    let server = MockServer::start().await;
    let pw = plotweaver(&server, "okay so the title of this book is the curious mind", "en", &["en"]).await;
    anthropic_replies(&server, "none yet", r#"{"title": "The Curious Mind", "insert": "", "replace": []}"#).await;

    let change = talkam_core::write_document(document(""), &pw, &anthropic(&server)).await.unwrap();
    assert_eq!(change.title.as_deref(), Some("The Curious Mind"));
    assert_eq!(change.insert, "");
}

#[tokio::test]
async fn edits_only_apply_to_text_that_is_in_the_document() {
    let server = MockServer::start().await;
    let pw = plotweaver(&server, "delete the last sentence", "en", &["en"]).await;
    anthropic_replies(
        &server,
        "Bisi walked home.",
        r#"{"title": null, "insert": "", "replace": [{"find": " It rained.", "with": ""}, {"find": "Not there", "with": "x"}]}"#,
    )
    .await;

    let change = talkam_core::write_document(document("Bisi walked home. It rained."), &pw, &anthropic(&server)).await.unwrap();
    assert_eq!(change.replace, vec![talkam_core::Replacement { find: " It rained.".into(), with: String::new() }]);
}

#[tokio::test]
async fn without_a_model_the_words_go_in_as_heard() {
    let server = MockServer::start().await;
    let pw = plotweaver(&server, "Ṣé o ti jẹun?", "yo", &["yo"]).await;
    let none = Model::from_settings("none", "", "", "");

    let change = talkam_core::write_document(document(""), &pw, &none).await.unwrap();
    assert_eq!(change.insert, "Ṣé o ti jẹun?");
    assert!(change.title.is_none());
}

#[tokio::test]
async fn sends_the_whole_dictionary() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/transcriptions"))
        .and(body_string_contains("\"Name99\""))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "text": "Name99 don come", "detected_language": "pcm" })))
        .expect(1)
        .mount(&server)
        .await;
    let pw = Plotweaver::with_base_url("pw-key", format!("{}/v1", server.uri())).unwrap();
    let mut words: Vec<String> = (0..100).map(|i| format!("Name{i}")).collect();
    words.push("a phrase that is far too long to be a word".into());
    assert_eq!(pw.transcribe_file(vec![1, 2, 3], "note.ogg", &words.into()).await.unwrap().text, "Name99 don come");
}

#[tokio::test]
async fn a_long_recording_goes_up_in_parts() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/transcriptions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "text": "one part.", "detected_language": "en" })))
        .expect(3)
        .mount(&server)
        .await;
    let pw = Plotweaver::with_base_url("pw-key", format!("{}/v1", server.uri())).unwrap();
    let eleven_minutes = vec![0i16; 16_000 * 60 * 11];
    let heard = pw.transcribe(&eleven_minutes, &Dictionary::default()).await.unwrap();
    assert_eq!(heard.text, "one part. one part. one part.");
}

fn long_speech() -> talkam_core::Transcript {
    let text = (0..300).map(|i| format!("This is sentence number {i}.")).collect::<Vec<_>>().join(" ");
    talkam_core::Transcript { text, main: Some("en".into()), languages: vec!["en".into()] }
}

#[tokio::test]
async fn long_speech_is_written_part_by_part_to_the_end() {
    let server = MockServer::start().await;
    let pw = Plotweaver::with_base_url("pw-key", format!("{}/v1", server.uri())).unwrap();
    anthropic_replies(&server, "number 0.", "The start.").await;
    anthropic_replies(&server, "number 299.", "The end.").await;
    anthropic_replies(&server, "number 150.", "The middle.").await;
    let mut request = input(WriteIn::Spoken);
    request.heard = Some(long_speech());
    let text = dictate(request, &pw, &anthropic(&server)).await.unwrap().text;
    assert_eq!(text, "The start.\n\nThe middle.\n\nThe end.");
}

#[tokio::test]
async fn a_cut_off_reply_is_replaced_with_what_was_said() {
    let server = MockServer::start().await;
    let pw = plotweaver(&server, "abeg send am before four", "pcm", &["pcm"]).await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "content": [{ "type": "text", "text": "Abeg send" }], "stop_reason": "max_tokens",
        })))
        .mount(&server)
        .await;
    let result = dictate(input(WriteIn::Spoken), &pw, &anthropic(&server)).await.unwrap();
    assert_eq!(result.text, "abeg send am before four");
}

#[tokio::test]
async fn a_broken_reply_never_reaches_the_document() {
    let server = MockServer::start().await;
    let pw = plotweaver(&server, "Bisi walked home", "en", &["en"]).await;
    anthropic_replies(&server, "none yet", r#"{"title": null, "insert": "Bisi walked"#).await;
    let change = talkam_core::write_document(document(""), &pw, &anthropic(&server)).await.unwrap();
    assert_eq!(change.insert, "Bisi walked home");
}

#[tokio::test]
async fn no_internet_is_told_apart_from_other_errors() {
    let pw = Plotweaver::with_base_url("pw-key", "http://127.0.0.1:9/v1").unwrap();
    let error = pw.transcribe(&[0; 100], &Dictionary::default()).await.unwrap_err();
    assert!(error.is_offline());
    assert!(!pw.reachable().await);
}

#[tokio::test]
async fn exact_uses_no_model_and_polished_asks_for_more() {
    let server = MockServer::start().await;
    let pw = plotweaver(&server, "ehm I go come, I go come tomorrow", "pcm", &["pcm"]).await;
    let exact = DictationInput { cleanup: Cleanup::Exact, ..input(WriteIn::Spoken) };
    let result = dictate(exact, &pw, &anthropic(&server)).await.unwrap();
    assert_eq!(result.text, "ehm I go come, I go come tomorrow");
    assert_eq!(server.received_requests().await.unwrap().iter().filter(|r| r.url.path() == "/v1/messages").count(), 0);

    anthropic_replies(&server, "asked for polished writing", "I go come tomorrow.").await;
    let polished = DictationInput { cleanup: Cleanup::Polished, ..input(WriteIn::Spoken) };
    assert_eq!(dictate(polished, &pw, &anthropic(&server)).await.unwrap().text, "I go come tomorrow.");
}

#[tokio::test]
async fn an_answer_is_never_typed_in_place_of_the_words() {
    let server = MockServer::start().await;
    let pw = plotweaver(&server, "how do I cook jollof rice", "en", &["en"]).await;
    anthropic_replies(&server, "speech", &"First wash the rice well and then ".repeat(8)).await;
    let result = dictate(input(WriteIn::Spoken), &pw, &anthropic(&server)).await.unwrap();
    assert_eq!(result.text, "how do I cook jollof rice");
}

#[tokio::test]
async fn a_word_heard_the_way_it_sounds_is_spelled_right() {
    let server = MockServer::start().await;
    let pw = plotweaver(&server, "tell oluwa ni shola", "pcm", &["pcm"]).await;
    let dictionary = Dictionary {
        words: vec!["Oluwanishola".into()],
        sounds: [("Oluwanishola".to_string(), vec!["oluwa ni shola".to_string()])].into(),
    };
    let request = DictationInput { dictionary, ..input(WriteIn::Spoken) };
    assert_eq!(dictate(request, &pw, &Model::None).await.unwrap().text, "tell Oluwanishola");
    let sent = server.received_requests().await.unwrap();
    assert!(String::from_utf8_lossy(&sent[0].body).contains("Oluwanishola|oluwa ni shola"));
}

#[tokio::test]
async fn data_saver_sends_small_files() {
    let server = MockServer::start().await;
    let pw = plotweaver(&server, "hello", "en", &["en"]).await;
    let sound = vec![1000i16; 16_000 * 10];
    pw.transcribe(&sound, &Dictionary::default()).await.unwrap();
    pw.saving_data(true).transcribe(&sound, &Dictionary::default()).await.unwrap();
    let sent = server.received_requests().await.unwrap();
    let find = |body: &[u8], what: &[u8]| body.windows(what.len()).any(|w| w == what);
    assert!(find(&sent[0].body, b"RIFF") && find(&sent[0].body, b"speech.wav"));
    assert!(find(&sent[1].body, b"OpusHead") && find(&sent[1].body, b"speech.ogg"));
    assert!(sent[1].body.len() * 8 < sent[0].body.len());
}

#[tokio::test]
async fn a_saved_command_runs_by_its_name() {
    let server = MockServer::start().await;
    let pw = plotweaver(&server, "Make it formal.", "en", &["en"]).await;
    anthropic_replies(&server, "Rewrite this for a bank manager", r#"{"text":"Good morning, sir."}"#).await;
    let saved = SavedCommand { name: "make it formal".into(), instruction: "Rewrite this for a bank manager".into(), shortcut: String::new() };
    let request = CommandInput { saved: vec![saved], ..spoken(Some("how far".into())) };
    assert_eq!(command(request, &pw, &anthropic(&server)).await.unwrap().text, "Good morning, sir.");
}

#[tokio::test]
async fn reads_what_the_account_used() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/usage/summary"))
        .and(header("X-API-Key", "pw-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "currency": "USD", "start": "2026-12-01", "end": "2026-12-27",
            "totals": { "requests": 12, "units": { "characters": 300.0, "audio_seconds": 1200.5, "voices": 0 }, "cost": 1.25 },
        })))
        .mount(&server)
        .await;
    let pw = Plotweaver::with_base_url("pw-key", format!("{}/v1", server.uri())).unwrap();
    let usage = pw.usage("2026-12-01", "2026-12-27").await.unwrap();
    assert_eq!((usage.requests, usage.audio_seconds, usage.cost, usage.currency.as_str()), (12, 1200.5, 1.25, "USD"));
}
