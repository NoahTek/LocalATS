use super::super::parse::{
    find_ascii_ci, looks_like_company, looks_like_title, split_title_at_company,
};

const DESCRIPTION_STOP_WORDS: &[&str] = &[
    "responsible",
    "managing",
    "manage",
    "handling",
    "handle",
    "working",
    "worked",
    "leading",
    "building",
    "developing",
    "developed",
    "designing",
    "designed",
    "executing",
    "executed",
    "advising",
    "assisting",
    "assisted",
    "providing",
    "provided",
    "analyzing",
    "analysing",
    "maintaining",
    "supporting",
    "overseeing",
    "coordinating",
    "creating",
    "delivering",
    "driving",
    "performing",
    "looking",
    "seeking",
    "specializing",
    "versed",
    "involved",
    "engaged",
    "dealing",
    "trading",
    "selling",
    "buying",
    "ensuring",
    "achieving",
    "identifying",
    "assessing",
    "reporting",
    "with",
    "where",
    "which",
    "who",
    "currently",
    "previously",
    "duties",
    "responsibilities",
    "experience",
    "experienced",
    "for",
    "from",
    "since",
    "during",
    "using",
    "across",
    "including",
];

fn normalize_word_token(raw: &str) -> String {
    raw.trim_matches(|c: char| {
        matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | '(' | ')' | '[' | ']')
    })
    .to_lowercase()
}

fn word_spans(s: &str) -> Vec<(usize, usize, &str)> {
    let mut spans = Vec::new();
    let mut in_word = false;
    let mut start = 0;
    for (idx, ch) in s.char_indices() {
        if ch.is_whitespace() {
            if in_word {
                spans.push((start, idx, &s[start..idx]));
                in_word = false;
            }
        } else if !in_word {
            start = idx;
            in_word = true;
        }
    }
    if in_word {
        spans.push((start, s.len(), &s[start..]));
    }
    spans
}

fn is_connector_token(tok: &str) -> bool {
    matches!(tok, "and" | "&" | "/" | "-" | "–" | "—")
}

fn has_strong_company_token(s: &str) -> bool {
    // Avoid classifying phrases like "Financial Analyst" as a company solely on "financial".
    s.split(|c: char| !c.is_alphanumeric())
        .any(|w| !w.is_empty() && !w.eq_ignore_ascii_case("financial") && looks_like_company(w))
}

fn extract_company_prefix(s: &str) -> Option<(String, &str)> {
    let spans = word_spans(s);
    let limit = spans.len().min(8);
    let mut last_valid: Option<(usize, usize)> = None;

    for i in 0..limit {
        let raw_tok = spans[i].2;
        if matches!(raw_tok, "-" | "–" | "—" | "•" | "|")
            || (raw_tok.starts_with('(') && last_valid.is_some())
        {
            break;
        }

        let norm = normalize_word_token(raw_tok);
        if norm.is_empty() {
            if last_valid.is_some() {
                break;
            }
            continue;
        }
        if DESCRIPTION_STOP_WORDS.contains(&norm.as_str())
            || (i == 0 && matches!(norm.as_str(), "a" | "an" | "the" | "provide"))
        {
            break;
        }

        let cand = s[..spans[i].1].trim_end_matches([',', ';', ':', '-', '–', '—']);
        let is_dangling_conn = matches!(norm.as_str(), "of" | "and" | "&");
        if !is_dangling_conn
            && looks_like_company(cand)
            && (!looks_like_title(cand) || has_strong_company_token(cand))
        {
            last_valid = Some((cand.len(), spans[i].1));

            if matches!(norm.as_str(), "ltd" | "limited" | "inc" | "corp" | "llp")
                || raw_tok.ends_with([',', ';', ':'])
            {
                break;
            }

            let next_is_company_cont = spans.get(i + 1).is_some_and(|(_, _, next_raw)| {
                let next_norm = normalize_word_token(next_raw);
                if DESCRIPTION_STOP_WORDS.contains(&next_norm.as_str()) {
                    return false;
                }
                looks_like_company(&next_norm)
                    || matches!(next_norm.as_str(), "of" | "and" | "&" | "india")
                    || (i + 2..limit.min(i + 4)).any(|j| {
                        let j_norm = normalize_word_token(spans[j].2);
                        !DESCRIPTION_STOP_WORDS.contains(&j_norm.as_str())
                            && looks_like_company(&j_norm)
                    })
            });
            if !next_is_company_cont {
                break;
            }
        } else if last_valid.is_some() && !is_dangling_conn {
            let has_upcoming_company = (i + 1..limit.min(i + 3)).any(|j| {
                let j_norm = normalize_word_token(spans[j].2);
                !DESCRIPTION_STOP_WORDS.contains(&j_norm.as_str()) && looks_like_company(&j_norm)
            });
            if !has_upcoming_company {
                break;
            }
        }
    }

    last_valid.map(|(end_clean, end_span)| (s[..end_clean].to_string(), s[end_span..].trim()))
}

fn extract_title_prefix(s: &str) -> Option<(String, &str)> {
    let spans = word_spans(s);
    let limit = spans.len().min(7);
    let mut last_valid: Option<(usize, usize)> = None;
    let mut of_remaining: usize = 0;

    for i in 0..limit {
        let raw_tok = spans[i].2;
        if matches!(raw_tok, "•" | "|") || (raw_tok.starts_with('(') && last_valid.is_some()) {
            break;
        }
        if matches!(raw_tok, "-" | "–" | "—") {
            let has_next_title = (i + 1..limit.min(i + 3)).any(|j| {
                let j_norm = normalize_word_token(spans[j].2);
                !DESCRIPTION_STOP_WORDS.contains(&j_norm.as_str()) && looks_like_title(&j_norm)
            });
            if last_valid.is_some() && !has_next_title {
                break;
            }
            continue;
        }

        let norm = normalize_word_token(raw_tok);
        if norm.is_empty() {
            if last_valid.is_some() {
                break;
            }
            continue;
        }
        if DESCRIPTION_STOP_WORDS.contains(&norm.as_str()) {
            break;
        }

        let cand = s[..spans[i].1].trim_end_matches([',', ';', ':', '-', '–', '—']);
        if of_remaining > 0 {
            if !is_connector_token(&norm) && norm != "of" && looks_like_title(cand) {
                last_valid = Some((cand.len(), spans[i].1));
            }
            of_remaining -= 1;
            if of_remaining == 0 || raw_tok.ends_with([',', ';', ':']) {
                break;
            }
            continue;
        }

        let is_dangling_conn = is_connector_token(&norm) || norm == "of";
        if !is_dangling_conn && looks_like_title(cand) {
            last_valid = Some((cand.len(), spans[i].1));

            if raw_tok.ends_with([',', ';', ':']) {
                break;
            }

            let Some((_, _, next_raw)) = spans.get(i + 1) else {
                break;
            };
            let next_norm = normalize_word_token(next_raw);
            if DESCRIPTION_STOP_WORDS.contains(&next_norm.as_str()) {
                break;
            }

            if next_norm == "of"
                && matches!(
                    norm.as_str(),
                    "head"
                        | "director"
                        | "lead"
                        | "manager"
                        | "specialist"
                        | "coordinator"
                        | "architect"
                )
                && spans.get(i + 2).is_some_and(|(_, _, w)| {
                    !DESCRIPTION_STOP_WORDS.contains(&normalize_word_token(w).as_str())
                })
            {
                of_remaining = 2; // "of" + department noun
                continue;
            }

            let conn_to_title = is_connector_token(&next_norm)
                && (i + 2..limit.min(i + 5)).any(|j| {
                    let j_norm = normalize_word_token(spans[j].2);
                    !DESCRIPTION_STOP_WORDS.contains(&j_norm.as_str()) && looks_like_title(&j_norm)
                });
            let prefix_mod_to_title = matches!(
                norm.as_str(),
                "lead" | "associate" | "head" | "director" | "executive" | "intern"
            ) && (i + 1..limit.min(i + 3)).any(|j| {
                let j_norm = normalize_word_token(spans[j].2);
                !DESCRIPTION_STOP_WORDS.contains(&j_norm.as_str()) && looks_like_title(&j_norm)
            });
            let adjacent_title = looks_like_title(&next_norm);

            if !(conn_to_title || prefix_mod_to_title || adjacent_title) {
                break;
            }
        }
    }

    last_valid.map(|(end_clean, end_span)| (s[..end_clean].to_string(), s[end_span..].trim()))
}

pub(super) fn parse_title_company_from_fragment(
    fragment: &str,
) -> (Option<String>, Option<String>) {
    let clean = fragment.trim();
    if clean.is_empty() || clean.len() > 240 {
        return (None, None);
    }

    if let Some((left, right)) = split_title_at_company(clean) {
        return (Some(left), Some(right));
    }

    // Handle "Title at Company <long trailing description>" where right > 60 chars caused split_title_at_company to bail
    for sep in [" at ", " @ "] {
        if let Some(idx) = find_ascii_ci(clean, sep) {
            let left = clean[..idx].trim();
            let right = clean[idx + sep.len()..].trim();
            if !left.is_empty() && left.len() <= 60 {
                if let Some((comp, _)) = extract_company_prefix(right) {
                    return (Some(left.to_string()), Some(comp));
                }
            }
        }
    }

    if clean.contains('|') {
        let mut title = None;
        let mut company = None;
        for part in clean.split('|').map(str::trim).filter(|p| !p.is_empty()) {
            if company.is_none() {
                if looks_like_company(part)
                    && (!looks_like_title(part) || has_strong_company_token(part))
                {
                    company = Some(part.to_string());
                    continue;
                }
                if let Some((c, _)) = extract_company_prefix(part) {
                    company = Some(c);
                    continue;
                }
            }
            if title.is_none() {
                if looks_like_title(part) {
                    title = Some(part.to_string());
                    continue;
                }
                if let Some((t, _)) = extract_title_prefix(part) {
                    title = Some(t);
                    continue;
                }
            }
        }
        if title.is_some() || company.is_some() {
            return (title, company);
        }
    }

    if looks_like_company(clean) && (!looks_like_title(clean) || has_strong_company_token(clean)) {
        return (None, Some(clean.to_string()));
    }
    if looks_like_title(clean) {
        return (Some(clean.to_string()), None);
    }

    if let Some((comp, rest)) = extract_company_prefix(clean) {
        let rest_clean = rest
            .trim_start_matches(['-', '–', '—', '(', ',', ';', ':', '|'])
            .trim_end_matches(')')
            .trim();
        let title = if looks_like_title(rest_clean) {
            Some(rest_clean.to_string())
        } else {
            extract_title_prefix(rest_clean).map(|(t, _)| t)
        };
        return (title, Some(comp));
    }

    if let Some((title, rest)) = extract_title_prefix(clean) {
        let had_punct_sep = rest.starts_with(['-', '–', '—', '(', ',', ';', ':', '|']);
        let rest_clean = rest
            .trim_start_matches(['-', '–', '—', '(', ',', ';', ':', '|'])
            .trim_end_matches(')')
            .trim();
        let company = if !rest_clean.is_empty()
            && (had_punct_sep
                || !rest_clean.split_whitespace().next().is_some_and(|w| {
                    DESCRIPTION_STOP_WORDS.contains(&normalize_word_token(w).as_str())
                })) {
            if looks_like_company(rest_clean)
                && (!looks_like_title(rest_clean) || has_strong_company_token(rest_clean))
            {
                Some(rest_clean.to_string())
            } else {
                extract_company_prefix(rest_clean).map(|(c, _)| c)
            }
        } else {
            None
        };
        return (Some(title), company);
    }

    (None, None)
}
