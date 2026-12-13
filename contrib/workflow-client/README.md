# Connect to a workflow Hand

Use the workflow mode of `centaur-session-cli` to see the same runs as the Hands page in the Console. It signs in with `cloudflared` through the staff gateway. The existing session mode still uses `CENTAUR_API_TOKEN`.

From the repository root, install Rust and `cloudflared`, then run `python3 contrib/workflow-client/install.py https://hands.example.org` with your team's HTTPS origin. The installer builds the locked Rust client and installs it under `~/.local/bin`. Add that directory to your PATH. Include `--rex` on macOS to register **Connect to Centaur Hand** and **Open in Rex**. That option needs Swift 6 and the Rex CLI at `~/.local/bin/rex`. The installer backs up the prior Rex configuration before appending its hook.

Run `centaur` or `centaur-session-cli hands --tui`. Use the arrow keys or **j** and **k** to select a run, **l** for recent job output on your own runs or those with shared channel controls, **o** for the corresponding web view, **r** to refresh, and **q** to quit. Press **Enter** and **y** to open a separate shell on your own Hand or one shared with your private Mattermost channel. **Ctrl+]** detaches and returns to the picker. The agent continues running. Your shell shares the agent's files and processes, so commands can change the results.

- `centaur hands` lists your active workflows and channel runs you can connect to.
- `centaur attach` opens the picker. `centaur attach <run-uuid> --hand <hand-id>` pins the original worker.
- `centaur logs <run-uuid> --follow` follows the latest 32 KiB of background job output observed by the agent. A job can be running between output checks.

### Saved files

In **Hands**, open your run and select **Artifacts**. Files stay available after
the Hand goes away, until they expire or you delete them. The launcher must
still belong to the originating channel. Permission to open a shared terminal
does not grant access to saved files.

```sh
centaur artifacts <run-uuid>
centaur artifacts <run-uuid> --download <artifact-uuid> --output ./results.json
```

The client checks the size and SHA-256 before creating the output and refuses
to overwrite an existing file. Treat saved files as untrusted agent output.

### Connecting from the browser

The browser link to Rex contains only run and worker IDs. The helper invokes the installed command after confirmation. It accepts neither a hostname nor a shell command from the link. The gateway checks Access identity, Mattermost membership, terminal permissions and the current lease on each connection. Connecting never provisions a worker.

Run `cargo test --locked -p centaur-session-cli` for the client tests. The macOS installer checks the URL parser before registering the app.
