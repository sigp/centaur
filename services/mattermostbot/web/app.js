"use strict";
const $ = (id) => document.getElementById(id);
let selected = location.pathname.split("/")[2];
const article = document.querySelector("article");
let current,
  ws,
  term,
  observer,
  loading = false,
  initial = true,
  logTimer;
const duration = (t) =>
  !Number.isFinite(t)
    ? "—"
    : t < 60
      ? Math.floor(t) + "s"
      : (t >= 3600 ? Math.floor(t / 3600) + "h " : "") + (Math.floor(t / 60) % 60) + "m";
const phases = {
  STARTING: "Starting the workflow",
  PROVISIONING: "Waiting for a worker",
  CONTINUE: "Working",
  WAIT: "Waiting on a background job",
  BLOCKED: "Reporting a blocker",
  LIMITED: "Reporting a limit",
  DONE: "Preparing the report",
};
const warnings = {
  stalled: "A scheduled check is over 20 minutes late.",
  expired: "The run has passed its deadline.",
  worker_missing: "The original worker disappeared. Connecting cannot create a replacement.",
  cleanup: "The run ended but its worker is still registered.",
};
const title = (r) =>
  r.command === "optimize"
    ? "Lynx optimization"
    : r.command === "reproduce"
      ? "Lighthouse reproduction"
      : r.workflow.replaceAll("_", " ");
const pretty = (s) => s[0].toUpperCase() + s.slice(1);
function fail(error) {
  $("alert").hidden = false;
  $("alert").textContent = error.message || "Unable to reach Centaur.";
}
async function api(path = "", opts = {}) {
  const response = await fetch("/api/runs" + path, { ...opts, cache: "no-store", redirect: "error" });
  const data = await response.json();
  if (!response.ok) throw new Error(data.error ?? "Unable to read this run.");
  return data;
}
function show(r, site) {
  if ((ws || logTimer) && (!r.attachable || r.hand !== current?.hand)) {
    disconnect();
    hideOutput();
  }
  current = r;
  $("empty").hidden = true;
  article.hidden = false;
  $("scope").textContent =
    "!" +
    r.command +
    "  /  " +
    new Date(r.started * 1000).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
  $("thread").href = site + "/_redirect/pl/" + r.root;
  $("id").textContent = r.run_id;
  $("title").textContent = title(r);
  $("state").textContent = r.ended
    ? pretty(r.outcome ?? r.state)
    : r.state === "sleeping"
      ? "Waiting"
      : pretty(r.state);
  $("state").className = "badge " + r.state;
  $("owner").textContent = r.owner ? "You started this run" : "Channel member";
  $("metrics").replaceChildren();
  for (const [name, value] of [
    ["Elapsed", duration(r.elapsed_seconds)],
    ["Time budget left", r.ended ? "—" : duration(r.remaining_seconds)],
    ["Turns used", r.max_turns ? (r.turns ?? 0) + " / " + r.max_turns : "—"],
  ]) {
    const box = document.createElement("div"),
      k = document.createElement("small"),
      v = document.createElement("b");
    k.textContent = name;
    v.textContent = value;
    box.append(k, v);
    $("metrics").append(box);
  }
  $("stage").textContent = r.ended ? "Run " + r.state : (phases[r.phase] ?? "Waiting for an update");
  $("timing").textContent = [
    r.last_check_seconds != null ? "Updated " + duration(r.last_check_seconds) + " ago" : "",
    !r.ended && r.next_check_seconds != null ? "Next check in " + duration(r.next_check_seconds) : "",
    r.model ?? "",
  ]
    .filter(Boolean)
    .join(" · ");
  $("warning").hidden = !warnings[r.attention];
  $("warning").textContent = warnings[r.attention] ?? "";
  $("worker").textContent = r.hand ?? (r.ended ? "No active worker" : "No worker attached");
  $("profile").textContent = r.profile ? pretty(r.profile) + " Hand" : "Worker";
  $("workerState").textContent = r.hand_state ?? "";
  $("stop").hidden = !r.owner || r.ended;
  $("actions").hidden = !r.attachable;
  $("hint").textContent = r.ended
    ? "See the original thread for the final update. The workspace is disposable."
    : !r.owner
      ? "Only the starter can view job output, connect or stop this run."
      : r.attachable
        ? "The terminal shares the workspace. Running commands can affect measurements."
        : "A terminal is available only while the original Hand is leased.";
  if (initial) {
    initial = false;
    const [action, ...rest] = location.hash.slice(1).split("-");
    history.replaceState(null, "", location.pathname);
    if (action === "stop" && r.owner && !r.ended) confirmAction("stop");
    if (action === "output" && r.attachable) showOutput();
    if (["terminal", "rex"].includes(action)) {
      if (rest.join("-") === r.hand && r.attachable) confirmAction(action);
      else fail(Error("That Hand is unavailable or you are not the starter."));
    }
  }
}
async function load() {
  if (loading) return;
  loading = true;
  try {
    const { runs, site } = await api();
    $("alert").hidden = true;
    $("count").textContent = runs.length;
    const r = selected
      ? runs.find((x) => x.run_id === selected)
      : (runs.find((x) => !x.ended) ?? runs[0]);
    $("runs").replaceChildren(
      ...runs.map((item) => {
        const a = document.createElement("a"),
          info = document.createElement("small");
        a.href = "/runs/" + item.run_id;
        a.textContent = title(item);
        info.textContent = [item.state, item.run_id.slice(0, 7), duration(item.elapsed_seconds)].join(
          " · ",
        );
        a.append(info);
        if (item === r) a.setAttribute("aria-current", "page");
        return a;
      }),
    );
    if (r) {
      if (!selected) {
        selected = r.run_id;
        history.replaceState(null, "", "/runs/" + selected);
      }
      show(r, site);
    } else {
      disconnect();
      hideOutput();
      current = undefined;
      article.hidden = true;
      $("empty").hidden = false;
      $("empty").querySelector("h1").textContent = selected ? "Run unavailable" : "No recent runs";
      $("empty").querySelector("p").textContent =
        "Runs are visible for seven days to members of the original channel.";
    }
  } catch (e) {
    fail(e);
    if (!current) $("empty").querySelector("h1").textContent = "Couldn’t load workflows";
  } finally {
    loading = false;
  }
}
function hideOutput() {
  clearInterval(logTimer);
  logTimer = null;
  $("logs").hidden = true;
  $("text").textContent = "";
}
async function showOutput() {
  hideOutput();
  const { run_id, hand } = current;
  $("logs").hidden = false;
  $("logs").scrollIntoView({ block: "nearest" });
  async function poll() {
    try {
      const data = await api(`/${run_id}/output/${hand}`);
      if ($("logs").hidden || current?.hand !== hand) return;
      const text = $("text");
      if (text.textContent !== data.output) {
        text.textContent = data.output || "Waiting for the first job check…";
        text.scrollTop = text.scrollHeight;
      }
    } catch (e) {
      hideOutput();
      fail(e);
    }
  }
  logTimer = setInterval(poll, 10000);
  await poll();
}
function disconnect() {
  observer?.disconnect();
  observer = null;
  const old = ws;
  ws = null;
  old?.close();
  term?.dispose();
  term = null;
  $("xterm").replaceChildren();
  $("shell").hidden = true;
}
function connect(r) {
  disconnect();
  $("shell").hidden = false;
  $("connected").textContent = "Connecting…";
  const socket = new WebSocket(`wss://${location.host}/api/runs/${r.run_id}/pty/${r.hand}`);
  ws = socket;
  socket.binaryType = "arraybuffer";
  term = new Terminal({
    cursorBlink: true,
    scrollback: 5000,
    allowProposedApi: false,
    fontSize: 14,
    fontFamily: "ui-monospace, Menlo, monospace",
    theme: { background: "#0e1a28" },
  });
  const fit = new FitAddon.FitAddon();
  term.loadAddon(fit);
  term.open($("xterm"));
  fit.fit();
  const resize = () => {
    if (ws === socket && socket.readyState === 1)
      socket.send(JSON.stringify({ type: "resize", cols: term.cols, rows: term.rows }));
  };
  observer = new ResizeObserver(() => {
    if (ws === socket) fit.fit();
  });
  observer.observe($("xterm"));
  term.onResize(resize);
  term.onData((data) => {
    if (socket.readyState === 1) socket.send(new TextEncoder().encode(data));
  });
  socket.onopen = () => {
    if (ws === socket) {
      $("connected").textContent = r.hand;
      resize();
      term.focus();
    }
  };
  socket.onmessage = (e) => {
    if (ws !== socket) return;
    if (typeof e.data !== "string") term.write(new Uint8Array(e.data));
  };
  socket.onclose = () => {
    if (ws === socket) {
      disconnect();
      fail(Error("Terminal closed. Check the run before reconnecting."));
    }
  };
  $("shell").scrollIntoView({ block: "center" });
}
async function confirmAction(action) {
  const r = current,
    stop = action === "stop",
    rex = action === "rex";
  const dlg = document.querySelector("dialog");
  $("question").textContent = stop
    ? "Cancel this workflow?"
    : rex
      ? "Open this Hand in Rex?"
      : "Open a shared shell?";
  $("details").textContent = stop
    ? "This ends the workflow and releases its workspace. Save any results first."
    : r.hand +
      " is running " +
      title(r) +
      ". You can change the agent’s files and processes. Close the shell to detach.";
  $("confirm").textContent = stop ? "Stop run" : rex ? "Launch Rex" : "Connect";
  $("confirm").className = stop ? "danger" : "primary";
  $("example").hidden = !rex;
  $("example").textContent = "centaur attach " + r.run_id + " --hand " + r.hand;
  dlg.returnValue = "";
  dlg.showModal();
  dlg.onclose = async () => {
    if (dlg.returnValue !== "accept") return;
    try {
      if (!current || r.run_id !== current.run_id || !current.owner) throw Error("Run unavailable");
      if (stop) {
        const view = await api("/" + r.run_id + "/stop", {
          method: "POST",
          headers: { "x-centaur-confirm": r.run_id },
        });
        await load();
        if (!["cancelled", "completed", "failed"].includes(view.state))
          fail(Error("Cancellation is not confirmed. Check again."));
      } else if (!current.attachable || r.hand !== current.hand)
        throw Error("The original Hand is gone.");
      else if (rex) location.href = `centaur-hand://attach/${r.run_id}/${r.hand}`;
      else connect(r);
    } catch (e) {
      fail(e);
    }
  };
}
for (const item of ["terminal", "stop", "rex"]) $(item).onclick = () => confirmAction(item);
$("output").onclick = showOutput;
$("hideLogs").onclick = hideOutput;
$("detach").onclick = disconnect;
$("reload").onclick = load;
window.addEventListener("pagehide", disconnect);
load();
setInterval(() => {
  if (!document.hidden) load();
}, 20000);
