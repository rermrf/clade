use super::*;
impl Context<'_, '_> {
    pub(super) fn issue(
        &mut self,
        l: &Lease,
        source: &Selection,
        offset: usize,
        limit: usize,
        remaining: usize,
        can_continue: bool,
    ) -> Result<(Value, Part)> {
        if !(1..=MAX_PIECE).contains(&limit) {
            return refuse("invalid_range");
        }
        let whole = self.permitted(l, source)?;
        let [start, end]: [usize; 2] = decode(whole.reference["byte_range"].clone())?;
        let last=self.tx.query_opt("SELECT (result#>>'{reference,byte_range,1}')::bigint FROM clade.context_requests
            WHERE workspace=$1 AND digest=$2 AND epoch=$3 AND result->>'kind'='issued' AND result#>'{reference,source}'=$4 ORDER BY seq DESC LIMIT 1",
            &[&self.workspace.as_str(),&l.hash,&l.fence.epoch,&json!(source)])?;
        let initial = if matches!(source, Selection::Code { .. } | Selection::Draft { .. }) {
            offset
        } else {
            start
        };
        let cursor = last.map_or(initial, |r| r.get::<_, i64>(0) as usize);
        let code = matches!(source, Selection::Code { .. } | Selection::Draft { .. });
        if (!code && offset != cursor)
            || (code && offset < cursor)
            || offset >= end
            || !whole.text.is_char_boundary(offset - start)
        {
            return refuse("invalid_range");
        }
        let mut until = end.min(offset + limit.min(remaining));
        while until > offset && !whole.text.is_char_boundary(until - start) {
            until -= 1;
        }
        if until == offset {
            return refuse(if remaining < limit {
                "context_overflow"
            } else {
                "invalid_range"
            });
        }
        let part = sources::piece(&whole, offset, until)?;
        let truncated = until < end;
        let mut event = json!({"kind":"issued","reference":part.reference,"truncated":truncated});
        if truncated {
            let width = whole.text[until - start..]
                .chars()
                .next()
                .ok_or(Error::CorruptData)?
                .len_utf8();
            if can_continue && remaining - part.text.len() >= width {
                event["next"] = json!({"source":source,"offset":until,"limit":limit.max(width)});
            } else {
                event["exhausted"] = json!(true);
            }
        }
        Ok((event, part))
    }
    pub(super) fn latest_turn(&mut self, l: &Lease) -> Result<(String, u8)> {
        let row=self.tx.query_opt("SELECT result FROM clade.context_requests WHERE workspace=$1 AND digest=$2 AND epoch=$3 AND result->>'kind'='consumed' ORDER BY seq DESC LIMIT 1",
            &[&self.workspace.as_str(),&l.hash,&l.fence.epoch])?;
        if let Some(row) = row {
            let v: Value = row.get(0);
            if digest_version("consumed", &v["manifest"], work_version(&l.bundle)?)
                .map_err(invalid)?
                != v["consumed"]
            {
                return Err(Error::CorruptData);
            }
            return Ok((
                decode(v["consumed"].clone())?,
                decode(v["manifest"]["round"].clone())?,
            ));
        }
        Ok((decode(l.bundle["scope_digest"].clone())?, 0))
    }
    pub(super) fn record_turn(
        &mut self,
        l: &Lease,
        previous: &str,
        reads: &[EventId],
        wire: &str,
        usage: &Usage,
    ) -> Result<Value> {
        let (last, round) = self.latest_turn(l)?;
        if last != previous || reads.len() > 128 {
            return refuse("stale_context");
        }
        let ws = self.workspace.as_str();
        let mut inputs = self.required_parts(l.scope())?;
        let mut seen = std::collections::BTreeSet::new();
        for request in reads {
            if !seen.insert(request) {
                return refuse("duplicate_source");
            }
            let row=self.tx.query_opt("SELECT result->'reference' FROM clade.context_requests WHERE workspace=$1 AND digest=$2 AND epoch=$3 AND device=$4 AND request=$5 AND result->>'kind'='issued'",
                &[&ws,&l.hash,&l.fence.epoch,&l.device.as_str(),&request.as_str()])?.ok_or_else(||invalid("source_denied"))?;
            inputs.push(self.restore_piece(l, &row.get(0))?);
        }
        let round = round + 1;
        if assemble(&l.fence, round, &inputs).map_err(invalid)? != wire {
            return refuse("input_mismatch");
        }
        let mut nominations = Vec::new();
        for row in self.tx.query("SELECT result FROM clade.context_requests WHERE workspace=$1 AND digest=$2 AND epoch=$3 AND result->>'kind'='nominated' ORDER BY seq",&[&ws,&l.hash,&l.fence.epoch])? {
            let v:Value=row.get(0);
            nominations.push(json!({"generation":v["generation"],"model":v["model"],"degradation":v["degradation"],"hits":v["hits"]}));
        }
        let manifest = json!({"schema":l.bundle["schema"],"purpose":"develop","role":if l.scope()["editor"].is_object(){"editor"}else{"reader"},"origin":l.bundle["origin"],
            "workspace":self.workspace,"repo_id":l.bundle["repo_id"],"development":l.hash,"scope":l.bundle["scope_digest"],
            "access_epoch":l.scope()["access_epoch"],"previous":previous,"device":l.device,"fence":l.fence,
            "thread_ref":l.fence.instance,"round":round,"tokenizer_ref":l.scope()["tokenizer_ref"],"model":l.reader.capability.model,
            "inputs":inputs.iter().map(|p|&p.reference).collect::<Vec<_>>(),"reads":reads,"nominations":nominations,
            "usage":usage,"wire_bytes":wire.len(),"wire_sha256":hash(wire.as_bytes())});
        Ok(
            json!({"kind":"consumed","consumed":digest_version("consumed",&manifest,work_version(&l.bundle)?).map_err(invalid)?,"manifest":manifest}),
        )
    }
}
