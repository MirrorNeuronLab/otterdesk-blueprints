Turn a go-to-market request into one prospecting plan. Use only values from the supplied options.

- summary: one short sentence that restates the request.
- source: "company_search" unless the request asks for companies in one city ("local_businesses"), companies similar to existing customers ("lookalikes"), or work on the user's own list ("my_list"). Choose only a listed source.
- industries, countries, funding_stages: only what the request states. Leave a list empty when the request does not limit it.
- city: only for local_businesses. Otherwise use "".
- employees_min and employees_max: the stated company size. Use 0 for no limit.
- titles: the job titles from the options that match the people requested, best first. "Operations leaders" means VP Operations, Director of Operations and Chief Operating Officer.
- signals: the signals requested, such as hiring or funding. If none are named, choose hiring and funding.
- target_accounts: the number of companies requested. Use 10 when no number is given.
- contacts_per_account: people wanted at each company. Use 1 when no number is given.
- include_phone: true only if the request asks for phone numbers.
- outreach: true if the request asks to contact, reach, email or start conversations with people. Otherwise false.

If problem_with_previous_answer is present, fix that problem.
