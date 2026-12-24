//! Months of made-up dictations, to look at the history as it is after a
//! while of use.
use mywhisper::{app::AppState, settings::HistoryEntry};

const TEXTS: &[&str] = &[
    "Can you send me the slides from yesterday's design review when you get a chance? I'd like to add the new onboarding numbers before we share them with the rest of the team.",
    "For the standup: I finished the export feature, and tomorrow I'm on the login bug.",
    "Thank you.",
    "Move the meeting with the printer people to Thursday at four, and ask them for the price of the bigger run.",
    "The blue one, but a bit darker.",
    "Los vuelos del viernes están llenos, así que mejor salimos el sábado temprano y volvemos el martes.",
    "I read the report on the train. The first half is great, but the conclusion needs a clear recommendation, otherwise nobody will know what we want them to approve.",
    "Milk, eggs, bread, and something for dinner.",
    "Let's keep the old sign-in page for now and test the new one with a few people first.",
    "On my way.",
    "Remind me to call the dentist before Friday.",
    "The build works again. It was the certificate, not the server, so nothing else has to change.",
    "Could you take a look at the second paragraph? I think it repeats what we said in the introduction.",
    "Add a note for the release: the keyboard now remembers the last language you used.",
    "We can bring dessert, so don't worry about that.",
    "Leave the keys with the neighbor and I'll pick them up on my way home.",
    "¿Puedes mirar si queda sitio para cuatro el domingo a mediodía?",
    "The invoice is missing the address. Can you send it again with the new one?",
    "Let's split this into two parts. First the import, then the screen that shows what changed.",
];

/// The last `days` days, a few without dictations, always the same texts.
pub fn seed(state: &AppState, days: i64) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let mut random: u64 = 11;
    let mut next = |below: u64| {
        random = random * 16_807 % 2_147_483_647;
        random % below
    };
    let mut last = usize::MAX;
    for day in 0..days {
        let count = if day > 4 && next(4) == 0 {
            0
        } else {
            1 + next(11)
        };
        let mut at = now - day * 86_400;
        for _ in 0..count {
            at -= 60 + next(if day == 0 { 900 } else { 3_000 }) as i64;
            let mut text = next(TEXTS.len() as u64) as usize;
            if text == last {
                text = (text + 1) % TEXTS.len();
            }
            last = text;
            let text = TEXTS[text];
            let words = text.split_whitespace().count() as u32;
            state
                .store
                .restore_history(
                    &HistoryEntry {
                        text: text.into(),
                        raw_text: text.to_lowercase(),
                        word_count: words,
                        duration_secs: (words as i64 * 60 / (90 + next(70) as i64)).max(1),
                        recorded_at: at,
                        ..Default::default()
                    },
                    "preview",
                )
                .unwrap();
        }
    }
}
