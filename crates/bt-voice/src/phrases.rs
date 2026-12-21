use serde::Deserialize;

pub const WAKE: &str = "backtrack";
const LEAD_INS: [&str; 2] = ["hey", "okay"];
const POLITE: &str = "please";
const MIN_CONFIDENCE: f32 = 0.2;

const PLAIN: [&str; 14] = [
    "clip",
    "clip that",
    "clip it",
    "clip this",
    "save that",
    "save it",
    "save this",
    "save clip",
    "save the clip",
    "save that clip",
    "save a clip",
    "take a clip",
    "grab that",
    "record that",
];

const SPANS: [(&str, u32); 12] = [
    ("ten seconds", 10),
    ("fifteen seconds", 15),
    ("twenty seconds", 20),
    ("thirty seconds", 30),
    ("forty five seconds", 45),
    ("sixty seconds", 60),
    ("minute", 60),
    ("one minute", 60),
    ("ninety seconds", 90),
    ("two minutes", 120),
    ("three minutes", 180),
    ("five minutes", 300),
];

const DECOYS: [&str; 15] = [
    "black truck",
    "back to",
    "back track",
    "back up",
    "go back",
    "black",
    "truck",
    "track",
    "clip",
    "save",
    "record",
    "recording",
    "clean clip",
    "that clip",
    "the clip",
];

const COMMON: &str = "a an the i you he she we they it is was be to of and in on at for with my your this that \
what where who how not no yes do did can will should would could just so but or if up down out off over back go \
get got let me us him her them bit lot some all one two now here there then too very really yeah okay oh wait look \
see come take make know think want need";

pub const EXAMPLES: [&str; 5] = [
    "backtrack clip that",
    "backtrack save that",
    "hey backtrack clip it",
    "backtrack clip the last thirty seconds",
    "backtrack save the last two minutes",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Order {
    pub words: String,
    pub seconds: Option<u32>,
}

#[must_use]
pub fn orders() -> Vec<Order> {
    let mut out: Vec<Order> = PLAIN
        .iter()
        .map(|words| Order {
            words: words.to_string(),
            seconds: None,
        })
        .collect();
    for verb in ["clip", "save"] {
        for (span, seconds) in SPANS {
            out.push(Order {
                words: format!("{verb} the last {span}"),
                seconds: Some(seconds),
            });
        }
    }
    out
}

#[must_use]
pub fn commands() -> Vec<String> {
    PLAIN.iter().map(std::string::ToString::to_string).collect()
}

pub fn grammar() -> String {
    let wakes: Vec<String> = std::iter::once(WAKE.to_string())
        .chain(LEAD_INS.iter().map(|lead| format!("{lead} {WAKE}")))
        .collect();
    let mut phrases = Vec::new();
    for wake in &wakes {
        for order in orders() {
            phrases.push(format!("{wake} {}", order.words));
            phrases.push(format!("{wake} {} {POLITE}", order.words));
        }
    }
    phrases.extend(DECOYS.iter().map(std::string::ToString::to_string));
    phrases.extend(COMMON.split_whitespace().map(str::to_string));
    phrases.push("[unk]".to_string());
    serde_json::to_string(&phrases).unwrap_or_default()
}

fn same_word(heard: &str, wanted: &str) -> bool {
    let is_article = |word: &str| word == "a" || word == "the";
    heard == wanted || (is_article(heard) && is_article(wanted))
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Word {
    pub word: String,
    #[serde(default)]
    pub conf: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Utterance {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub result: Vec<Word>,
}

impl Utterance {
    #[must_use]
    pub fn parse(json: &str) -> Utterance {
        serde_json::from_str(json).unwrap_or_default()
    }

    #[must_use]
    pub fn addressed(&self) -> bool {
        self.result.iter().any(|word| word.word == WAKE)
    }

    #[must_use]
    pub fn spoken(&self) -> String {
        self.result
            .iter()
            .map(|word| word.word.as_str())
            .filter(|word| *word != "[unk]")
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[must_use]
    pub fn order(&self) -> Option<Order> {
        let words = &self.result;
        let orders = orders();
        for (at, wake) in words.iter().enumerate() {
            if wake.word != WAKE {
                continue;
            }
            let rest = &words[at + 1..];
            let best = orders
                .iter()
                .filter(|order| {
                    let wanted: Vec<&str> = order.words.split(' ').collect();
                    rest.len() >= wanted.len()
                        && rest
                            .iter()
                            .zip(&wanted)
                            .all(|(word, want)| same_word(&word.word, want))
                })
                .max_by_key(|order| order.words.split(' ').count());
            let Some(order) = best else {
                continue;
            };
            let used = order.words.split(' ').count();
            let sure = std::iter::once(wake)
                .chain(&rest[..used])
                .all(|word| word.conf >= MIN_CONFIDENCE);
            if sure {
                return Some(order.clone());
            }
        }
        None
    }
}
