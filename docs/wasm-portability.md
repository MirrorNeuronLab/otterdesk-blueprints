# Blueprint and skill runtime compatibility

The local checkout contains 23 indexed blueprints. `index.json` is the catalog inventory. The tables describe the executable workers in the compiled manifests. Core handles workflow routing separately. A Wasm export can run without Docker even when another step in the same blueprint requires it.

## Blueprints with new Wasm work

| Blueprint | Work executed in Wasm | Workers or services needed for the complete workflow |
| --- | --- | --- |
| VC assistant | Company packet selection and all seven valuation formulas. Cost-to-Duplicate calls the separate scoring-framework component through WIT. | 21 Python workers use Docker or Native runner for input capture, job checkpoints, research, model-backed actor reviews and reports. |
| VC assistant (Wasmtime) | All 22 workers are Rust WASI commands. Eleven pinned WIT dependencies cover document conversion, research, evidence, scoring, reporting and shared SDK blocks. | The host supplies admitted files, job knowledge and watch state, model access and the configured native skill providers. See [the workflow and Rust source](../vc_assistant/README.md). |
| Procurement manager | A standalone Wasmtime step verifies the case evidence, evaluates the decimal decision policy and commits the result for review. | Eight Python workers use Docker or Native runner for intake, retrieval, comparison, approval and publication. The default manifest retains its GPU placement. |
| Mac security investigator | A standalone Wasmtime step reconciles immutable scan batches, calls the temporal-graph skill and pins the ledger revision used for reporting. | Three Native workers on the submitting Mac handle capture, assessment and publication. The scoped Python skill writes SQLite. There is no Docker worker. |
| General computer use | Each solver turn builds its allowed action schema in Wasm. Wasm also projects the saved answer and audit into the report. | Three Docker workers and a Native runner Mac companion. The installed permission owner and the run's desktop lease gate actual observation and input. |
| Litigation analyst | All 11 workers run Rust WASI commands, including Core-managed investigation rounds and the approval gate. | The host supplies native model access, Membrane, admitted source capture and document/email conversion. No Python or Docker workflow worker is required. |
| Procurement manager (Wasmtime) | All seven workers run the Rust procurement command with immutable case assessment and in-app review receipts. | The host supplies native model, document, public research and report services. |
| Mac security investigator (Wasmtime) | All four workers run the Rust capture, temporal reconciliation, investigation and report command. | The submitting Mac supplies its admitted unified-log connection and native temporal-graph and report providers. |
| Software architecture advisor | A WIT export scores the captured structural facts and revision history. | Five Python workers use Docker or Native runner. One reviewer runs in OpenShell. The workflow retains the repository, graph, embedding and admitted read-only review services. |
| GTM planner (local package) | The campaign brief validator runs in Wasm on each proposal. | Two Native workers provide the persistent service and collaboration endpoint. Research and the selected model require their configured services. |
| GTM executor (local package) | The checked subject, plain text and escaped HTML for each draft are produced in Wasm. | Two Native workers retain inbox handling, approval, suppression and durable delivery receipts. Live delivery requires the configured account. |

The Mac investigator and both GTM packages have no Docker workers by default. The Python VC assistant, procurement manager and software architecture advisor also support Docker-free Python worker placement. From the root of a prepared blueprint checkout, select the local package and its driver with the updated SDK.

```sh
mn blueprint run ./vc_assistant_docker --set skill_runtime.driver=native
```

The Python VC assistant, procurement manager and software architecture advisor keep `docker_worker` as the default for existing deployments. Native runner installs the declared Python packages in a prepared worker environment. The browser, graph, OCR, model and OpenShell services retain their own installation and resource requirements. General computer use retains its isolated Docker solver because its Mac permission owner verifies the container identity.

For the six embedded policies the Python worker calls the submitted Wasm library. The same exports can run under standalone Wasmtime or inside a prepared Docker or native Python environment. Install the SDK's `wasm` extra for an embedded policy. Use the Wasmtime CLI for a standalone library probe. Core provides the artifact and skill host imports used by the two standalone workflow steps.

## Other blueprints

| Blueprint | Compiled workers | Runtime dependency |
| --- | --- | --- |
| Software verifier suite | 12 Wasmtime | Existing Wasm coordinator and review components with Core mailbox, review and model services. |
| Functional verifier, security verifier, compatibility verifier, reliability verifier | Four Wasmtime workers per blueprint | Existing Wasm verification stages and scoped Core services. |
| CCTV operator | Native runner, with a Compose microservice and a Wasm decision component | Live NVIDIA video pipeline and Cosmos model. A Wasm run ends after 15 minutes, so the sandboxed Native operator does the waiting. |
| CT reader | Docker | Pinned CT model and CUDA inference service. |
| DeepStream hotel tracker | Docker | NVIDIA DeepStream and Isaac Sim. |
| Drug discovery research assistant | Docker | Specialized DrugCLIP checkpoint and CUDA runtime. |
| LiDAR scene builder | Wasmtime, Docker | Wasmtime checks the PLY header. The GPU container runs the NuRec scene conversion. |
| OCR worker | Docker | LibreOffice prepares documents. The NVIDIA OCR microservice uses the admitted GPU. |
| Transcription worker | Docker | FFmpeg prepares audio. The transcription microservice serves the registered NVFP4 model. |
| Web lab operator | Docker | Isaac Sim lab environment and GPU. |
| Personal writing-style imitation (local package) | Native runner | Linux GPU training environment, Axolotl and LoRA model assets. |

## All 37 packaged skills

Each skill keeps its Python distribution and import path. The WIT interface is `mirror-neuron:skills/<skill-name>@1.0.0`. Each package's generated Agent Skills reference includes its actual signatures. The three instruction-only guidance bundles have no executable entrypoint.

| Implementation | Skills |
| --- | --- |
| Rust component (5) | code-search, comparison-evidence, folder-files, static-code-analysis, verification-checks |
| Componentized Python (15) | actor-review, autonomous-research, client-report, code-generation, first-draft-slides, generate-fake-data, implementation-plan, market-research, marketing-email, meeting-summary, process-map, scoring-framework, spreadsheet-analysis, text-analysis, vendor-comparison |
| Component backed by an installed skill or native service (15) | beam-analysis, computer-use, docs-to-markdown, email-delivery, email-receive-agentmail, email-send-resend, evidence-engine, graph-analysis, live-video-analysis, macos-logs, opencode, public-research-orchestrator, temporal-graph, web-browser, web-report |
| WIT adapter with a Docker microservice (2) | nvidia-ocr, nvidia-transcribe |

The generated package-local `SKILL.md` lists the JSON argument names for each native WIT operation. An embedded Python worker can link its installed skill wheels with `mn_sdk.blueprint.wasm.link_skill_providers` and bind a prepared session to a granted method.

The first two groups run their exported operations in the component. The NVIDIA adapters call a separately managed service on the job’s GPU allocation. Folder discovery can read a granted directory. A native-backed component imports a service for its named operations. Core checks the pinned skill and the step's method grants, then invokes the exact owning wheel on the execution node. The Python packages retain their original platform requirements.

- Text document conversion, BEAM analysis, evidence scoring, frame hashing, public-source normalization, temporal calculations and email preview can use their installed wheel without an external account or device.
- Ledger ingestion and revision queries use run-scoped artifact references and the Job database. Document conversion, OCR and transcription accept committed binary references for inputs larger than the inline message limit. OCR and transcription resolve their `microservice` bindings to the model and image digest declared for the calling Job.
- A prepared connection supplies browser access, graph queries, video capture, Mac logs, the desktop permission owner, OpenShell reviews and mail accounts. The connection owner enforces its scope. An outbound message or desktop action requires an opaque receipt for the reviewed action.

## Verification coverage

The catalog binary tests check all 37 pins. They compare a real operation from each componentized Python skill against its pip implementation, exercise each Rust library and call every exported native bridge operation through a controlled provider that returns both success and failure. WAC also linked each binary to a separate Wasm co-worker compiled from the published WIT interface. Calls through all 37 linked co-workers passed on macOS, in a read-only Linux Docker container and in a live OpenShell sandbox using the architecture advisor's pinned base image. Production account, physical device and GPU operations require the corresponding live integrations.

The six blueprint libraries also passed 14 comparisons against the original Python results in standalone Wasmtime, native Python, Docker and OpenShell. All eight packages passed archive export, reopening, recompilation and component staging with matching fingerprints. Separate workflow tests exercised a procurement case and the Mac evidence history through their actual Wasmtime commands, including a downstream Python read and replay. These are stage and interface checks. A production run of a whole blueprint additionally requires the services in its row.

The submission SDK prepared both placements for all 47 switchable Python workers. Core's Native runner executed the staged policies for VC assistant, litigation analyst, software architecture advisor and both GTM packages. Offline workflow fixtures for VC screening and procurement approval passed with each placement.

An offline pip installation of the built SDK, its Wasm extra and the Resend skill
also passed in clean macOS, Docker and OpenShell environments. A direct Python
call and a call through the actual WIT bridge returned the same message preview.
The embedded worker rejected an ungranted delivery call before selecting a provider.
Each environment also verified a 2.1 MB committed binary input. A native Python
worker called the document-conversion WIT export on a 2.21 MB committed text file
and received the complete Markdown through the installed skill wheel.
Production deployment requires publishing and installing builds containing these
interfaces in the submission SDK, executor runtime and workers.

## Complete Rust blueprint gate

Run `scripts/check_rust_blueprints.py` with Python 3.12 and the declared sibling
skill packages in the test environment. `--list` shows the inventory. The gate
reads `index.json`, prepares all ten packages containing Rust source, runs their
Wasmtime workflow tests without skips, then runs the SDK's complete VC fixture
with fresh and cached packets. It includes the mixed Mac blueprint's Rust
reconciler and three Native workers. Model, browser and Mac-log observations
are explicit synthetic fixtures; Membrane and the component execution are real.
These tests verify workflow behavior and artifact integrity, not model quality
or access to a user's live devices and accounts.

```sh
python3.12 scripts/check_rust_blueprints.py \
  --sdk ../mirror-neuron-set/mn-sdk \
  --skills ../mirror-neuron-set/mn-skills \
  --runner ../mirror-neuron-set/MirrorNeuron/native/wasmtime-runner/target/release/mn-wasmtime-runner \
  --membrane-serve ../mirror-neuron-set/mn-sdk/rust/target/debug/examples/serve
```

The gate reads SDK, Core and skill sources without changing them. Rust payload
changes must also rebuild their packaged components with the matching
`rebuild_*_wit.py` script before this gate. A prepared manifest alone is not a
completed workflow.
