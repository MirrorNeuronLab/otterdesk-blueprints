"""Choose which company packets need processing from their verified fingerprints."""


def build_queue(packets, previous_state, force_reprocess):
    previous_companies = previous_state.get("companies") if isinstance(previous_state.get("companies"), dict) else {}
    queue = []
    for company, slug, fingerprint, paths in packets:
        previous = previous_companies.get(slug) if isinstance(previous_companies.get(slug), dict) else {}
        unchanged = previous.get("fingerprint") == fingerprint
        use_cached = unchanged and not force_reprocess
        previous_run_id = previous.get("last_run_id") or previous_state.get("run_id")
        cache_policy = {
            "company_slug": slug,
            "fingerprint": fingerprint,
            "previous_fingerprint": previous.get("fingerprint"),
            "previous_run_id": previous_run_id,
            "cache_source": "watch_state_and_company_artifacts" if use_cached else "",
            "freshness": "unchanged_cached" if use_cached else ("forced_reprocess" if force_reprocess and unchanged else "fresh_or_changed"),
            "force_reprocess": bool(force_reprocess),
            "decision": "reuse_cached_outputs" if use_cached else "process_company_packet",
        }
        queue.append(
            {
                "company_id": slug,
                "company_name": company,
                "company_slug": slug,
                "fingerprint": fingerprint,
                "document_count": len(paths),
                "status": "unchanged_skipped" if use_cached else "new_or_changed",
                "previous_fingerprint": previous.get("fingerprint"),
                "previous_run_id": previous_run_id,
                "cache_policy": cache_policy,
                "source_refs": paths,
            }
        )
    return queue
