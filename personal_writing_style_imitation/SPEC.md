# Personal Writing-Style Imitation specification

Each writer has a private host directory with content-addressed corpus snapshots, versioned LoRA weights, training records, reviews, and a pointer to the active adapter. The shared checkpoint stays immutable. A run carries only a profile identifier and an opaque queue ID. It returns the chosen adapter identifier and a word count after the result has been committed locally.

## Inputs and data handling

The local CLI ingests original writing and authentic draft-to-final pairs supplied by the operator. Mail archives require exact sender-address matches and omit common quoted-reply and forwarded-message blocks. Continuation prompts are built from the supplied opening, format, or mail subject. Targets are excerpts of the supplied writing. Read DOC, ODT and RTF through a local LibreOffice conversion to DOCX. Report files that can't be read, and continue with the others. Clean line endings and Unicode without rewriting the author’s wording, paragraph breaks, or punctuation.

Group related file stems, draft groups, and mail threads before splitting. Join groups that share a complete text, a target, or an identical 24-word passage. Assign groups deterministically to train, validation, and test. Keep the assignments of the active corpus and adapter as the corpus grows, so that trained writing does not become held-out writing. Move a group only when a split would be empty. Use train to update adapter weights and validation for training loss. Bind each adapter to the dataset snapshot used for training. The test set drives paired base and adapter comparisons under matched local decoding.

## Continuous learning

`learn` rereads the profile's registered folder and saves a new corpus snapshot. It converts only files whose size or modification time changed. A file that is still being edited, or can't be read, keeps its last readable text.

Record a fingerprint of every generated output. Leave a document out of the corpus when it repeats an output or when more than half of its 24-word passages come from outputs. Authentic draft pairs stay.

Train when the words in added or removed paragraphs reach the configured threshold. Measure from the corpus of the active adapter or of the last attempt, whichever is closer. Always train a new adapter from the base model on the complete corpus. Earlier writing is not forgotten, and deleted writing has no influence on the new adapter. Use every training example at least once. Try a failed training up to three times before waiting for new writing.

Compare the new adapter with the active one on validation examples. Activate it only when style similarity and token overlap stay within the configured tolerance. Keep the test split out of this decision. Record the scores with the adapter.

Only one learning process runs per profile. Retention applies to adapters that learning created. It never removes the active adapter, one trained by hand, one with evaluations, or one that a queued request needs. Remove corpus snapshots that no saved adapter, the active corpus or the last attempt uses.

Continuous learning runs in the local CLI, not in a Run. The Run's sandbox has neither a GPU nor access to the writing folder.

## Sent mail

`sent_mail.py` runs on the author's Mac and needs no profile. It starts one Computer Use run through the public `mn blueprint run` command, scoped to the Mail app, with a fixed task: save the Sent mailbox as raw messages under a unique name in Downloads. The task forbids sending, changing and deleting mail. Computer Use applies its own safety rules to every step.

The two blueprints share only that task and the exported file. The screen model never transcribes mail, because the learner needs the exact wording. Code, not the screen model, enforces "sent only": keep a message when its single `From` address is one of the author's. Store the author's own text, address, subject and message IDs. Leave out recipients, attachments and quoted mail.

Merge by message ID and replace the collection atomically, so a repeated or partial export removes nothing. Delete only the export with the unique name, and only after its messages are saved. An export supplied by the author stays. A file that is not a mailbox, or that holds no mail from the author, changes nothing.

## Execution boundary

The Native runner block runs on the operator's own computer, in the sandbox, and may write only to the private writing store. It finds that store in the account's home folder, not in the worker's HOME. On Linux the sandbox exposes no GPU devices, so real training and generation use the local CLI. A `--fake-llm` run rehearses the saved request without loading Gemma and leaves the request queued. Document conversion and Axolotl subprocess execution use the operator’s local Python sandbox and private data directory. The CLI uses the existing Axolotl installation and pre-cached model. Runtime inputs accept only local queue identifiers. The platform handles execution and completion.

Training and generation require an NVIDIA CUDA device with at least 64 GiB per device. Use Gemma 4 E4B IT, BF16 LoRA, frozen multimodal encoders and assistant-only loss. Smoke and full training use separate output and data-cache paths. A supervisor process ties Axolotl to the learner. When the learner stops for any reason, including SIGKILL, or the time limit passes, the supervisor kills the training and its workers. The unfinished adapter is never activated. An atomic pointer update activates a complete adapter after the training checks pass.

## Acceptance

Generation enforces a hard cap of 500 whitespace-delimited words. Requests can lower the cap. The same prompt framing asks both models to preserve supplied facts, names, and intent. Held-out evaluation records stylometric similarity, token overlap, number recall when applicable, and blinded preferences when the user supplies votes. Qualification for an individual requires higher held-out style fidelity and preserved meaning in the user’s review.
