# Connect to a workflow Hand

Use the workflow mode of `centaur-session-cli` to see the same runs as the Hands page in the Console. It signs in with `cloudflared` through the staff gateway. The existing session mode still uses `CENTAUR_API_TOKEN`.

From the repository root, install Rust and `cloudflared`, then run `python3 contrib/workflow-client/install.py https://hands.example.org` with your team's HTTPS origin. The installer builds the locked Rust client and installs it under `~/.local/bin`. Add that directory to your PATH.

Run `centaur` or `centaur-session-cli hands --tui`. Use the arrow keys or **j** and **k** to select a run, **l** for recent job output on your own runs or those with shared channel controls, **a** to browse and view saved artifacts inline (press **Enter** on a file name to open it, **Esc** to go back), **o** for the corresponding web view, **r** to refresh, and **q** to quit. Press **Enter** and **y** to open a separate shell on your own Hand or one shared with your private Mattermost channel. **Ctrl+]** detaches and returns to the picker. The agent continues running. Your shell shares the agent's files and processes, so commands can change the results.

- `centaur hands` lists your active workflows and channel runs you can connect to.
- `centaur attach` opens the picker. `centaur attach <run-uuid> --hand <hand-id>` pins the original worker.
- `centaur logs <run-uuid> --follow` streams the latest 32 KiB of live background job output from the Hand.

### Saved files

In **Hands**, open your run and select **Artifacts**. Files stay available after
the Hand goes away, until they expire or you delete them. The launcher must
still belong to the originating channel. Permission to open a shared terminal
does not grant access to saved files.

```sh
centaur artifacts <run-uuid>
centaur artifacts <run-uuid> --view logs-summary.txt
centaur artifacts <run-uuid> --download <artifact-uuid> --output ./results.json
```

The client checks the size and SHA-256 before creating the output and refuses
to overwrite an existing file. Treat saved files as untrusted agent output.

### Connecting from the browser

Deployments that configure `WORKFLOW_CLIENT_OPEN_LABEL` and `WORKFLOW_CLIENT_OPEN_SCHEME` on `mattermostbot` show an **Open in `<label>`** button and Mattermost card link that open `<scheme>://attach/<run-uuid>/<hand-id>` after confirmation. A local helper receives only the run and worker IDs—never a hostname or shell command—and the gateway checks Access identity, Mattermost membership, terminal permissions and the current lease on each connection. Connecting never provisions a worker.

Run `cargo test --locked -p centaur-session-cli` for the client tests.
