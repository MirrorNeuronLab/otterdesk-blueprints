# Procurement Manager smoke tests

## Offline sample

From the catalog checkout, run `mn blueprint validate ./procurement_manager`
and start **Simulation: GPU workstation quotes** in OtterDesk. The sample reads
the selected `examples/procurement_case/procurement_case.json`.

1. Confirm `review_procurement_case` is active and the final packet is pending
   while the owner review awaits a reply in Chat.
2. Approve each request as it appears. Review order is owner, finance, legal and
   security. The final report should show four simulated approvals on the same
   decision digest.
3. Verify Atlas costs $34,500 at order and $40,500 over 36 months, Cedar costs
   $34,800 for both, and Delta has no quote by its fixture deadline. The report
   and `approval-packet.md` should be labeled as simulation. Public-source
   refreshes should be zero.
4. Try the sample again and choose **Request changes** or **Reject**. Confirm
   the report records the decision and the run ends without opening another
   approval card.

## Manual material review

Use a separate input folder with `purchase_request.txt` and
`procurement_case.json`. Set `mode` to `MANUAL` and give the case a new
`case_id`. Reference the selected quote evidence in `evidence_ref` fields.
For a comparable case with a confirmed policy that requires owner review,
confirm Chat offers only that review during the run. Verify the final report
lists the owner's decision and any external roles still needed. With an
unconfirmed policy, verify the report shows `WAITING_FOR_USER`.
