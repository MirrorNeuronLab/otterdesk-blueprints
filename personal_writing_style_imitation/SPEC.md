# Personal Writing-Style Imitation specification

Each writer has a private host directory with content-addressed corpus snapshots, versioned LoRA weights, training records, reviews, and a pointer to the active adapter. The shared checkpoint stays immutable. A run carries only a profile identifier and an opaque queue ID. It returns the chosen adapter identifier and a word count after the result has been committed locally.

## Inputs and data handling

The local CLI ingests original writing and authentic draft-to-final pairs supplied by the operator. Mail archives require exact sender-address matches and omit common quoted-reply and forwarded-message blocks. Continuation prompts are built from the supplied opening, format, or mail subject. Targets are excerpts of the supplied writing. Clean line endings and Unicode without rewriting the author’s wording, paragraph breaks, or punctuation.

Group related file stems, draft groups, and mail threads before splitting. Join groups that share a complete text, a target, or an identical 24-word passage. Assign groups deterministically to train, validation, and test. Use train to update adapter weights and validation for training loss. Bind each adapter to the dataset snapshot used for training. The test set drives paired base and adapter comparisons under matched local decoding.

## Execution boundary

The Native runner block runs on the operator's own computer, in the sandbox, and may write only to the private writing store. It finds that store in the account's home folder, not in the worker's HOME. On Linux the sandbox exposes no GPU devices, so real training and generation use the local CLI. A `--fake-llm` run rehearses the saved request without loading Gemma and leaves the request queued. Document conversion and Axolotl subprocess execution use the operator’s local Python sandbox and private data directory. The CLI uses the existing Axolotl installation and pre-cached model. Runtime inputs accept only local queue identifiers. The platform handles execution and completion.

Training and generation require an NVIDIA CUDA device with at least 64 GiB per device. Use Gemma 4 E4B IT, BF16 LoRA, frozen multimodal encoders and assistant-only loss. Smoke and full training use separate output and data-cache paths. An atomic pointer update activates a complete adapter after the training checks pass.

## Acceptance

Generation enforces a hard cap of 500 whitespace-delimited words. Requests can lower the cap. The same prompt framing asks both models to preserve supplied facts, names, and intent. Held-out evaluation records stylometric similarity, token overlap, number recall when applicable, and blinded preferences when the user supplies votes. Qualification for an individual requires higher held-out style fidelity and preserved meaning in the user’s review.
