//! Demo catalog (spec §6): 48 hand-listed brands with real hosts, 30,000
//! personal contacts, 4,000 long-tail domains, and the pre-interned label sets.
//! Built sequentially and interned before the parallel row fill. The catalog
//! computes registrable domains itself (the model has no public suffix list).

use core::fmt::Write;

use super::rng::Rng;
use crate::dict::{Dictionaries, INBOX_LABEL, PartyInput};

/// Kind of sender, drives the unread probability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Brand,
    Tail,
    Personal,
}

/// `(display name, [(host, registrable)])`.
type Brand = (&'static str, &'static [(&'static str, &'static str)]);

const BRANDS: [Brand; 48] = [
    (
        "Apple",
        &[
            ("notifications.apple.com", "apple.com"),
            ("email.apple.com", "apple.com"),
            ("id.apple.com", "apple.com"),
        ],
    ),
    (
        "Amazon",
        &[
            ("email.amazon.com", "amazon.com"),
            ("amazon.com", "amazon.com"),
            ("amazon.fr", "amazon.fr"),
            ("amazon.co.jp", "amazon.co.jp"),
        ],
    ),
    (
        "GitHub",
        &[
            ("github.com", "github.com"),
            ("noreply.github.com", "github.com"),
        ],
    ),
    (
        "LinkedIn",
        &[
            ("linkedin.com", "linkedin.com"),
            ("e.linkedin.com", "linkedin.com"),
        ],
    ),
    (
        "Google",
        &[
            ("accounts.google.com", "google.com"),
            ("google.com", "google.com"),
        ],
    ),
    ("BBC", &[("email.bbc.co.uk", "bbc.co.uk")]),
    ("PayPal", &[("mail.paypal.com", "paypal.com")]),
    ("Netflix", &[("mailer.netflix.com", "netflix.com")]),
    ("Microsoft", &[("email.microsoft.com", "microsoft.com")]),
    ("Facebook", &[("facebookmail.com", "facebookmail.com")]),
    ("Slack", &[("slack.com", "slack.com")]),
    ("Notion", &[("notion.so", "notion.so")]),
    ("Figma", &[("figma.com", "figma.com")]),
    ("Dropbox", &[("dropbox.com", "dropbox.com")]),
    ("Atlassian", &[("am.atlassian.com", "atlassian.com")]),
    ("Medium", &[("medium.com", "medium.com")]),
    ("Substack", &[("substack.com", "substack.com")]),
    ("Stripe", &[("stripe.com", "stripe.com")]),
    (
        "Uber",
        &[("uber.com", "uber.com"), ("em.uber.com", "uber.com")],
    ),
    ("Airbnb", &[("airbnb.com", "airbnb.com")]),
    ("Booking.com", &[("booking.com", "booking.com")]),
    ("YouTube", &[("youtube.com", "youtube.com")]),
    ("Steam", &[("steampowered.com", "steampowered.com")]),
    ("Discord", &[("discord.com", "discord.com")]),
    ("Reddit", &[("redditmail.com", "redditmail.com")]),
    (
        "Stack Overflow",
        &[("stackoverflow.email", "stackoverflow.email")],
    ),
    ("GitLab", &[("gitlab.com", "gitlab.com")]),
    ("Docker", &[("docker.com", "docker.com")]),
    ("JetBrains", &[("jetbrains.com", "jetbrains.com")]),
    ("The New York Times", &[("nytimes.com", "nytimes.com")]),
    ("Le Monde", &[("lemonde.fr", "lemonde.fr")]),
    ("SNCF Connect", &[("sncf-connect.com", "sncf-connect.com")]),
    ("La Poste", &[("laposte.fr", "laposte.fr")]),
    ("Free", &[("free.fr", "free.fr")]),
    ("Orange", &[("orange.fr", "orange.fr")]),
    ("leboncoin", &[("leboncoin.fr", "leboncoin.fr")]),
    ("impots.gouv.fr", &[("impots.gouv.fr", "impots.gouv.fr")]),
    ("Spotify", &[("spotify.com", "spotify.com")]),
    ("X", &[("x.com", "x.com")]),
    ("Zoom", &[("zoom.us", "zoom.us")]),
    ("OpenAI", &[("openai.com", "openai.com")]),
    ("Twitch", &[("twitch.tv", "twitch.tv")]),
    ("Duolingo", &[("duolingo.com", "duolingo.com")]),
    ("Strava", &[("strava.com", "strava.com")]),
    (
        "Canva",
        &[
            ("canva.com", "canva.com"),
            ("engage.canva.com", "canva.com"),
        ],
    ),
    ("Vercel", &[("vercel.com", "vercel.com")]),
    ("Trello", &[("trello.com", "trello.com")]),
    ("Pinterest", &[("explore.pinterest.com", "pinterest.com")]),
];

const BRAND_LOCALS: [&str; 8] = [
    "no-reply",
    "notifications",
    "news",
    "info",
    "account",
    "security",
    "team",
    "updates",
];

const FIRST_NAMES: [&str; 64] = [
    "Alice",
    "Bruno",
    "Camille",
    "David",
    "Emma",
    "Fabien",
    "Gabriel",
    "Hugo",
    "Ines",
    "Jules",
    "Karim",
    "Lea",
    "Louis",
    "Manon",
    "Nathan",
    "Olivia",
    "Paul",
    "Quentin",
    "Raphael",
    "Sarah",
    "Thomas",
    "Ugo",
    "Victor",
    "William",
    "Yasmine",
    "Zoe",
    "Adam",
    "Chloe",
    "Elise",
    "Felix",
    "Julie",
    "Lucas",
    "Marie",
    "Nina",
    "Oscar",
    "Pierre",
    "Rose",
    "Simon",
    "Theo",
    "Lina",
    "Arthur",
    "Clara",
    "Eva",
    "Jade",
    "Leo",
    "Mila",
    "Noah",
    "Anna",
    "Ethan",
    "Lucie",
    "Maxime",
    "Sophie",
    "Antoine",
    "Charlotte",
    "Julien",
    "Laura",
    "Martin",
    "Pauline",
    "Romain",
    "Sacha",
    "Tom",
    "Alix",
    "Basile",
    "Diane",
];

const LAST_NAMES: [&str; 64] = [
    "Martin",
    "Bernard",
    "Thomas",
    "Petit",
    "Robert",
    "Richard",
    "Durand",
    "Dubois",
    "Moreau",
    "Laurent",
    "Simon",
    "Michel",
    "Lefebvre",
    "Leroy",
    "Roux",
    "David",
    "Bertrand",
    "Morel",
    "Fournier",
    "Girard",
    "Bonnet",
    "Dupont",
    "Lambert",
    "Fontaine",
    "Rousseau",
    "Vincent",
    "Muller",
    "Lefevre",
    "Faure",
    "Andre",
    "Mercier",
    "Blanc",
    "Guerin",
    "Boyer",
    "Garnier",
    "Chevalier",
    "Francois",
    "Legrand",
    "Gauthier",
    "Garcia",
    "Perrin",
    "Robin",
    "Clement",
    "Morin",
    "Nicolas",
    "Henry",
    "Roussel",
    "Mathieu",
    "Gautier",
    "Masson",
    "Marchand",
    "Duval",
    "Denis",
    "Dumont",
    "Marie",
    "Lemaire",
    "Noel",
    "Meyer",
    "Dufour",
    "Meunier",
    "Brun",
    "Blanchard",
    "Giraud",
    "Joly",
];

/// Personal mail providers and their share of contacts (percent).
const PERSONAL_DOMAINS: [(&str, u32); 7] = [
    ("gmail.com", 45),
    ("outlook.com", 15),
    ("hotmail.com", 10),
    ("yahoo.fr", 8),
    ("icloud.com", 8),
    ("orange.fr", 7),
    ("free.fr", 7),
];

const TAIL_TLDS: [&str; 8] = ["com", "io", "fr", "net", "co.uk", "de", "app", "dev"];
const TAIL_SUBDOMAINS: [&str; 3] = ["mail", "news", "info"];
const TAIL_LOCALS: [&str; 25] = [
    "info",
    "news",
    "contact",
    "hello",
    "team",
    "support",
    "noreply",
    "no-reply",
    "newsletter",
    "sales",
    "billing",
    "admin",
    "jobs",
    "events",
    "marketing",
    "updates",
    "alerts",
    "orders",
    "service",
    "help",
    "press",
    "community",
    "digest",
    "offers",
    "account",
];
const SYL_CONSONANTS: &[u8] = b"bcdfgklmnprstvz";
const SYL_VOWELS: &[u8] = b"aeiou";

/// User labels of the demo (besides `Inbox`).
pub(crate) const USER_LABELS: [&str; 12] = [
    "Receipts",
    "Travel",
    "Work",
    "Work/Projects",
    "Newsletters",
    "Family",
    "Finance",
    "Taxes",
    "Dev",
    "Photos",
    "Shopping",
    "Archive",
];

/// Number of personal contacts.
pub(crate) const PERSONAL_CONTACTS: usize = 30_000;
/// Number of long-tail domains.
pub(crate) const TAIL_DOMAINS: usize = 4_000;

/// Pre-interned label-set ids: `[inbox][none | single | pair]`.
pub(crate) struct LabelTable {
    /// `none[inbox]`.
    pub none: [u32; 2],
    /// `single[inbox][a]`.
    pub single: [[u32; 12]; 2],
    /// `pair[inbox][a][b]` (a ≠ b; symmetric).
    pub pair: [[[u32; 12]; 12]; 2],
}

/// Interned catalog ready for sampling.
pub(crate) struct Catalog {
    /// Brand + long-tail address ids in Zipf rank order (brands first).
    pub ranked: Vec<u32>,
    /// Kind of each entry of `ranked`.
    pub ranked_kind: Vec<Kind>,
    /// Personal contact address ids in rank order.
    pub personal: Vec<u32>,
    /// Every address (ranked + personal) in a shuffled order, for coverage rows.
    pub coverage: Vec<(u32, Kind)>,
    /// Label sets.
    pub labels: LabelTable,
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn shuffle<T>(v: &mut [T], rng: &mut Rng) {
    for i in (1..v.len()).rev() {
        let j = rng.below(i as u64 + 1) as usize;
        v.swap(i, j);
    }
}

/// Builds and interns the catalog into `d`, deterministically from `rng`.
pub(crate) fn build(d: &mut Dictionaries, rng: &mut Rng) -> Catalog {
    let mut buf = String::with_capacity(64);

    // Brands: 2–8 senders each; ranks interleave brands round-robin so the top of
    // the distribution spreads over many brands.
    let mut per_brand: Vec<Vec<u32>> = Vec::with_capacity(BRANDS.len());
    for (name, hosts) in BRANDS {
        let n = rng.range(2, 8) as usize;
        let mut ids = Vec::with_capacity(n);
        for (j, local) in BRAND_LOCALS.iter().take(n).enumerate() {
            let (host, domain) = hosts[j % hosts.len()];
            buf.clear();
            let _ = write!(buf, "{local}@{host}");
            ids.push(d.intern_party(&PartyInput {
                addr: &buf,
                name,
                host,
                domain,
            }));
        }
        per_brand.push(ids);
    }
    let mut ranked = Vec::new();
    let mut ranked_kind = Vec::new();
    for round in 0..BRAND_LOCALS.len() {
        for ids in &per_brand {
            if let Some(&a) = ids.get(round) {
                ranked.push(a);
                ranked_kind.push(Kind::Brand);
            }
        }
    }

    // Long tail: pronounceable domains, 30 % with a subdomain host, 1–25 senders.
    let mut tail = Vec::new();
    let mut made = 0;
    let mut name_buf = String::new();
    while made < TAIL_DOMAINS {
        name_buf.clear();
        for _ in 0..rng.range(2, 3) {
            name_buf.push(SYL_CONSONANTS[rng.below(SYL_CONSONANTS.len() as u64) as usize] as char);
            name_buf.push(SYL_VOWELS[rng.below(SYL_VOWELS.len() as u64) as usize] as char);
        }
        if rng.chance(0.4) {
            name_buf.push(SYL_CONSONANTS[rng.below(SYL_CONSONANTS.len() as u64) as usize] as char);
        }
        let tld = TAIL_TLDS[rng.below(TAIL_TLDS.len() as u64) as usize];
        let domain = format!("{name_buf}.{tld}");
        if d.domains().lookup(&domain).is_some() {
            continue;
        }
        made += 1;
        let host = if rng.chance(0.3) {
            let sub = TAIL_SUBDOMAINS[rng.below(TAIL_SUBDOMAINS.len() as u64) as usize];
            format!("{sub}.{domain}")
        } else {
            domain.clone()
        };
        let display = capitalize(&name_buf);
        let n = rng.range(1, TAIL_LOCALS.len() as u64) as usize;
        let start = rng.below(TAIL_LOCALS.len() as u64) as usize;
        for j in 0..n {
            let local = TAIL_LOCALS[(start + j) % TAIL_LOCALS.len()];
            buf.clear();
            let _ = write!(buf, "{local}@{host}");
            tail.push(d.intern_party(&PartyInput {
                addr: &buf,
                name: &display,
                host: &host,
                domain: &domain,
            }));
        }
    }
    shuffle(&mut tail, rng);
    ranked_kind.extend(core::iter::repeat_n(Kind::Tail, tail.len()));
    ranked.extend_from_slice(&tail);

    // Personal contacts: first.last{n}@provider, unique by construction.
    let total_pct: u32 = PERSONAL_DOMAINS.iter().map(|p| p.1).sum();
    let mut personal = Vec::with_capacity(PERSONAL_CONTACTS);
    for c in 0..PERSONAL_CONTACTS {
        let combo = c.wrapping_mul(2_654_435_761).wrapping_add(1_234) % 4096;
        let (first, last) = (FIRST_NAMES[combo / 64], LAST_NAMES[combo % 64]);
        let round = c / 4096;
        let mut pick = rng.below(u64::from(total_pct)) as u32;
        let mut provider = PERSONAL_DOMAINS[0].0;
        for (dom, pct) in PERSONAL_DOMAINS {
            if pick < pct {
                provider = dom;
                break;
            }
            pick -= pct;
        }
        buf.clear();
        let _ = write!(
            buf,
            "{}.{}",
            first.to_ascii_lowercase(),
            last.to_ascii_lowercase()
        );
        if round == 0 {
            if rng.chance(0.5) {
                let _ = write!(buf, "{}", rng.range(1, 99));
            }
        } else {
            let _ = write!(buf, "{}", round * 100 + rng.below(100) as usize);
        }
        let _ = write!(buf, "@{provider}");
        name_buf.clear();
        let _ = write!(name_buf, "{first} {last}");
        personal.push(d.intern_party(&PartyInput {
            addr: &buf,
            name: &name_buf,
            host: provider,
            domain: provider,
        }));
    }

    let mut coverage: Vec<(u32, Kind)> = ranked
        .iter()
        .copied()
        .zip(ranked_kind.iter().copied())
        .chain(personal.iter().map(|&a| (a, Kind::Personal)))
        .collect();
    shuffle(&mut coverage, rng);

    // Label sets: {Inbox?} × (none | 12 singles | 66 pairs), all pre-interned.
    let inbox = d.intern_label(INBOX_LABEL);
    let user: Vec<u32> = USER_LABELS.iter().map(|l| d.intern_label(l)).collect();
    let mut labels = LabelTable {
        none: [0; 2],
        single: [[0; 12]; 2],
        pair: [[[0; 12]; 12]; 2],
    };
    let mut scratch = Vec::with_capacity(3);
    for with_inbox in 0..2 {
        let base: &[u32] = if with_inbox == 1 { &[inbox] } else { &[] };
        scratch.clear();
        scratch.extend_from_slice(base);
        labels.none[with_inbox] = d.label_sets_mut().intern_set(&mut scratch);
        for a in 0..12 {
            scratch.clear();
            scratch.extend_from_slice(base);
            scratch.push(user[a]);
            labels.single[with_inbox][a] = d.label_sets_mut().intern_set(&mut scratch);
            for b in 0..12 {
                if a != b {
                    scratch.clear();
                    scratch.extend_from_slice(base);
                    scratch.extend_from_slice(&[user[a], user[b]]);
                    labels.pair[with_inbox][a][b] = d.label_sets_mut().intern_set(&mut scratch);
                }
            }
        }
    }

    Catalog {
        ranked,
        ranked_kind,
        personal,
        coverage,
        labels,
    }
}
