# Blueprint tests

OtterDesk catalog, product composition, dependency ranges, package transport,
activity and current-consumer checks live here. `mn-system-tests` keeps runtime
contracts and the `mn-blueprints` demo catalog.

Use the shared development environment with the SDK, API, CLI, Membrane benchmark
package and `mn-system-tests` test utilities installed:

```sh
uv pip install --python ../mirror-neuron-set/mn-system-tests/.venv/bin/python -r tests/requirements.txt
../mirror-neuron-set/mn-system-tests/.venv/bin/python -m pytest tests -q
```

`test_catalog_transport.py` checks that a package compiles the same after it is
moved or zipped. `test_catalog_blocks.py` checks that every stock block is valid,
locked and wired to a real function.
The existing product-specific tests remain alongside these catalog checks.

Native Rust integrations are opt-in and create isolated storage and ports:

```sh
RUN_OTTERDESK_NATIVE_CONTEXT_TESTS=1 ../mirror-neuron-set/mn-system-tests/.venv/bin/python -m pytest tests/test_native_context_integration.py tests/test_litigation_original_context_integration.py -q
```

The Litigation/public-source quality diagnostic is also owned here:

```sh
../mirror-neuron-set/mn-system-tests/.venv/bin/python tests/diagnostics/source_context_quality.py --help
```

It requires explicit `--live`, workspace/catalog paths, a fresh output directory,
an endpoint, model and installed digest. Runtime-only fault controls remain in
`mn_system_tests.benchmarks.runtime_quality`; no model run is part of the default gate.
