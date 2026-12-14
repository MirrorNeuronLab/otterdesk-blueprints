defmodule VerifierTimingTest do
  use MirrorNeuron.RuntimeCase, async: false
  @tag timeout: 900_000
  test "runs the prepared coworkers under the Core scheduler" do
    base = System.fetch_env!("MN_VERIFIER_BENCH_DIR")
    shared = Path.join(base, "shared")
    System.put_env("MN_RUNTIME_SHARED_STORAGE_ROOT", shared)
    System.put_env("MN_SHARED_STORAGE_ROOT", shared)

    drivers =
      MirrorNeuron.Cluster.Hardware.Advertisement.runtime_advertisement_info().runtime_drivers

    assert "wasmtime" in drivers

    MirrorNeuron.Cluster.Hardware.update_snapshot(
      Map.put(MirrorNeuron.RuntimeCase.gpu_hardware(), :runtime_drivers, drivers)
      |> Map.update!(:devices, fn [gpu] ->
        [%{gpu | memory_total_mb: 65536, memory_free_mb: 65536}]
      end)
      |> Map.put(:native_sdk_grpc, %{capabilities: ["resource_admission_v2"]})
    )

    for name <- String.split(System.fetch_env!("MN_VERIFIER_BENCH_PACKAGES"), ",") do
      bundle = Path.join(base, name)
      job = "bench-" <> String.replace(name, "_", "-")
      now = System.monotonic_time(:microsecond)
      assert {:ok, _definition} = MirrorNeuron.create_job(bundle, job_id: job)
      admitted = System.monotonic_time(:microsecond)
      assert {:ok, execution, _pid} = MirrorNeuron.start_run(job, run_id: job <> "-run")
      deadline = System.monotonic_time(:millisecond) + 90_000
      state = wait(execution, deadline)
      elapsed = (System.monotonic_time(:microsecond) - admitted) / 1_000_000
      File.write!(Path.join(bundle, "terminal.json"), Jason.encode!(state))

      IO.puts(
        "BENCHMARK " <>
          Jason.encode!(%{
            package: name,
            elapsed_s: elapsed,
            definition_s: (admitted - now) / 1_000_000,
            status: state["status"],
            job: execution,
            run_id: state["workflow_run_id"]
          })
      )

      assert state["status"] == "completed"
    end
  end

  defp wait(job, deadline) do
    {:ok, state} = MirrorNeuron.inspect_job(job)

    if state["status"] in ~w(failed cancelled completed) ||
         System.monotonic_time(:millisecond) >= deadline do
      state
    else
      case MirrorNeuron.Runtime.Interactions.command(%{"op" => "snapshot"}) do
        {:ok, snapshot} ->
          records =
            if is_list(snapshot),
              do: snapshot,
              else: snapshot["interactions"] || snapshot["items"] || []

          for record <- records,
              record["state"] == "pending",
              record["scope"]["execution_id"] == job do
            MirrorNeuron.Runtime.Interactions.command(%{
              "op" => "respond",
              "id" => record["id"],
              "command_id" => "bench-fixture-" <> record["id"],
              "expected_revision" => record["revision"],
              "answer" => %{"option_id" => "approve"}
            })
          end

        _ ->
          :ok
      end

      Process.sleep(30)
      wait(job, deadline)
    end
  end
end
