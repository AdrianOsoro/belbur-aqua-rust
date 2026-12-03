use super::*;

#[derive(Default)]
struct Evidence {
    credits: Vec<(usize, Receipt)>,
    reversals: Vec<(usize, Reversal)>,
}

/// In a pair, a report row identifies a record in a particular file. The visible source references
/// always use the original one-based file and CSV record numbers.
pub fn reconcile_pair(files: [&[u8]; 2], limit: usize, zone: Tz, ledger: Ledger) -> Result<Value, String> {
    if ledger.format != 2 {
        return Err("Expected paired ledger format 2.".into());
    }
    let mut evidence: IndexMap<String, Evidence> = IndexMap::new();
    let mut ranges = Vec::new();
    for (file, bytes) in files.into_iter().enumerate() {
        let parsed = statement_reader::read(bytes, limit, zone).map_err(|e| e.0)?;
        let parsed: Parsed = serde_json::from_value(parsed).map_err(|_| "Unreadable statement-reader result.")?;
        let mut days = BTreeSet::new();
        for row in parsed.rows {
            days.insert(
                DateTime::parse_from_rfc3339(&row.paid_at)
                    .map_err(|_| "Invalid date.")?
                    .with_timezone(&zone)
                    .date_naive(),
            );
            evidence.entry(row.receipt.clone()).or_default().credits.push((file, row));
        }
        if let (Some(first), Some(last)) = (days.first(), days.last()) {
            ranges.push([first.to_string(), last.to_string()]);
        }
        for row in parsed.reversals {
            evidence.entry(row.receipt.clone()).or_default().reversals.push((file, row));
        }
    }
    if ledger.ranges != ranges {
        return Err("Ledger coverage differs from the two statements.".into());
    }
    let from = ranges.iter().map(|r| &r[0]).min().ok_or(EMPTY)?.clone();
    let to = ranges.iter().map(|r| &r[1]).max().ok_or(EMPTY)?.clone();
    let mut selected = Parsed {
        rows: Vec::new(),
        reversals: Vec::new(),
    };
    let mut overlaps = Vec::new();
    let mut review = Vec::new();
    let mut conflicts = IndexMap::new();
    for (code, group) in evidence {
        let both = group.credits.first().zip(group.credits.last()).is_some_and(|(a, b)| a.0 != b.0);
        let mut amounts = HashSet::new();
        let mut sources = Vec::new();
        for (file, row) in &group.credits {
            amounts.insert(cents(&row.amount)?);
            sources.push(json!({"file":file+1,"row":row.row,"kind":"credit","amount":row.amount}));
        }
        for (file, row) in &group.reversals {
            sources.push(json!({"file":file+1,"row":row.row,"kind":"reversal","amount":row.amount}));
        }
        let conflict = both && amounts.len() > 1;
        let repeated_in_file = both && group.credits.len() > 2;
        if conflict || repeated_in_file || !group.reversals.is_empty() {
            review.push(json!({"receipt":code,"different_amounts":conflict,"reversal":!group.reversals.is_empty(),"repeated_in_file":repeated_in_file,"sources":sources}));
        } else if both {
            overlaps.push(json!({"receipt":code,"sources":sources}));
        }
        if conflict {
            conflicts.insert(code, Vec::new());
        } else {
            let take = if both { 1 } else { group.credits.len() };
            for (file, mut row) in group.credits.into_iter().take(take) {
                row.file = Some(file + 1);
                selected.rows.push(row);
            }
        }
        selected.reversals.extend(group.reversals.into_iter().map(|(_, r)| r));
    }
    let mut report = calculate(selected, zone, ledger, &mut conflicts, Some((from, to)))?;
    for item in &mut review {
        if let Some(ids) = item["receipt"].as_str().and_then(|code| conflicts.get(code)) {
            item["payment_ids"] = json!(ids);
        }
    }
    report["overlaps"] = json!(overlaps);
    report["review_receipts"] = json!(review);
    Ok(report)
}
