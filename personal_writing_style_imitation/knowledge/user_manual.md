# Personal Writing-Style Imitation

Import and train on the GPU host with the blueprint’s local CLI. Queue a draft or writing instruction and pass its request ID and profile ID when starting a Job Run. Read the output on the host with the CLI’s result command. The Job reports the adapter ID and word count.

The blueprint requires an NVIDIA GPU with at least 64 GiB of CUDA-addressable memory. Set a shorter output limit per request, or use the default 500 words. The evaluate and review commands compare a saved adapter with the base model on held-out writing. Use rollback to select an earlier adapter.
