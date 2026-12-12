# Connect to a workflow Hand

Install `uv` and `cloudflared`. From this directory, run `python3 install.py https://hands.example.org` with your team's actual workflow origin. Include `--rex` on macOS for the Rex palette action and the **Open in Rex** link. This needs Swift 6 and the Rex CLI at `~/.local/bin/rex`. The installer saves your prior Rex configuration before appending a single line and reloading it. Put `~/.local/bin` on your PATH.

- `centaur hands` lists your active workflows. Sign in with your staff account in the browser when prompted.
- `centaur attach` opens the picker. In Rex, choose **Connect to Centaur Hand**. You can also use `centaur attach <run-uuid> --hand <hand-id>` to pin a specific worker.
- `centaur logs <run-uuid> --follow` shows the latest 32 KiB of background job output observed by the agent. A job can be running between output checks.
- **Ctrl+]** detaches. The agent keeps running. Every terminal opens a separate shell sharing the agent's processes and workspace. Commands you run may change its files, consume resources or interfere with results.

The browser link to Rex contains only the run and worker IDs. The helper uses the fixed installed command, prompts for confirmation and never accepts a hostname or command from a link. The server checks Access identity, Mattermost membership, ownership and the current lease on every connection. An ended or replaced worker cannot be reopened.

Run `uv run --no-project --with websocket-client==1.9.0 python test_client.py` for the client tests. The macOS installer checks the URL parser before registering the app.
