import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { MemoryRouter, Routes, Route } from "react-router";
import { afterEach, expect, it, vi } from "vitest";
import { Hands } from "./Hands";
import { intent } from "./Workspace";
import { liveHand, title, type LocalTerminalOpener, type Run } from "./api";

const run: Run = {
  run_id: "123e4567-e89b-12d3-a456-426614174000",
  owner: true,
  hand: "hnd_abcdef123456",
  state: "running",
  attachable: true,
  ended: false,
  root: "r".repeat(26),
  command: "trial",
  workflow: "trial_run",
  title: "Trial run",
  started: 100,
};
const opener: LocalTerminalOpener = { label: "Terminal App", scheme: "centaur-hand" };
const id = "/runs/" + run.run_id;
function page(runs: Run[], url: string, localOpener?: LocalTerminalOpener) {
  const fetch = vi.fn(async (path: string) => {
    if (path.endsWith("/artifacts")) return Response.json([
      { id: "artifact-id", name: "samples.json", size: 42, sha256: "f".repeat(64), expires: 1900000000 },
      { id: "binary-id", name: "archive.tar.gz", size: 128, sha256: "a".repeat(64), expires: 1900000000 },
    ]);
    if (path.endsWith("/artifacts/artifact-id")) {
      return new Response('{"delta_us":33.49,"html":"<img onerror=alert(1)>"}', {
        headers: { "content-type": "application/octet-stream" },
      });
    }
    if (path.endsWith("/artifacts/binary-id")) {
      return new Response(new Uint8Array([0x1f, 0x8b, 0x08, 0x00, 0x00]), {
        headers: { "content-type": "application/octet-stream" },
      });
    }
    if (path.endsWith("/stop")) return Response.json({ state: "cancelled" });
    return Response.json(
      path === "/api/runs"
        ? { runs, site: "https://chat.example.org", commands: [], ...(localOpener ? { opener: localOpener } : {}) }
        : { output: "<img onerror=alert(1)>" },
    );
  });
  vi.stubGlobal("fetch", fetch);
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[url]}>
        <Routes>
          <Route path="/runs/:id" element={<Hands />} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return fetch;
}
afterEach(() => vi.unstubAllGlobals());

it("requires an authorized exact lease on terminal and local opener links", () => {
  expect(title(run)).toBe("Trial run");
  expect(title({ ...run, title: undefined })).toBe("trial run");
  for (const [prefix, expected] of [
    ["open", "local"],
    ["rex", "local"],
    ["terminal", "terminal"],
  ] as const) {
    const link = "#" + prefix + "-" + run.hand;
    expect(intent(link, run, true)).toBe(expected);
    expect(intent(link, { ...run, owner: false }, true)).toBe(expected);
    for (const change of [{ attachable: false }, { ended: true }, { hand: "hnd_0123456789ab" }]) {
      expect(intent(link, { ...run, ...change }, true)).toBe("expired");
    }
  }
  expect(intent("#open-" + run.hand, run, false)).toBe("expired");
  expect(liveHand({ ...run, hand: "../bad" })).toBeNull();
});

it("keeps output as text and never opens a shell on arrival", async () => {
  const ws = vi.fn();
  vi.stubGlobal("WebSocket", ws);
  page([run], id + "#terminal-" + run.hand);
  expect(await screen.findByText("Open a shared shell?")).toBeVisible();
  expect(await screen.findByText("<img onerror=alert(1)>")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(ws).not.toHaveBeenCalled();
});

it.each([
  run,
  { ...run, owner: false, can_manage: true },
  { ...run, owner: false, can_manage: true, hand: null, attachable: false, state: "pending" },
])("requires explicit Stop confirmation for owner=$owner, state=$state", async (selected) => {
  const fetch = page([selected], id + "#stop");
  const button = await screen.findByRole("button", { name: "Stop run" });
  expect(fetch.mock.calls.some(([p]) => p.endsWith("/stop"))).toBe(false);
  fireEvent.click(button);
  await waitFor(() =>
    expect(fetch).toHaveBeenCalledWith(
      "/api" + id + "/stop",
      expect.objectContaining({ method: "POST", headers: { "x-centaur-confirm": run.run_id } }),
    ),
  );
});

it("shows shared output, both terminals and Stop while crediting the actual starter", async () => {
  page([{ ...run, owner: false, can_manage: true }], id + "#output", opener);
  expect(await screen.findByText("<img onerror=alert(1)>")).toBeVisible();
  expect(screen.getByText("Channel run")).toBeVisible();
  expect(screen.queryByText("You started this")).toBeNull();
  for (const name of ["Terminal", "Open in Terminal App", "Stop"]) {
    expect(screen.getByRole("button", { name })).toBeVisible();
  }
  expect(screen.queryByRole("button", { name: "Artifacts" })).toBeNull();
});

it("shows a Copy CLI button instead of a local opener when no opener is configured", async () => {
  const writeText = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, "clipboard", {
    value: { writeText },
    configurable: true,
  });
  page([{ ...run, owner: false, can_manage: true }], id + "#output");
  expect(await screen.findByRole("button", { name: "Terminal" })).toBeVisible();
  expect(screen.queryByRole("button", { name: /^Open in / })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Copy CLI" }));
  await waitFor(() => expect(writeText).toHaveBeenCalledWith(`centaur attach ${run.run_id} --hand ${run.hand}`));
});

it("keeps owner downloads available after the Hand is gone", async () => {
  const fetch = page([{ ...run, ended: true, state: "completed", hand: null, attachable: false }], id);
  fireEvent.click(await screen.findByRole("button", { name: "Artifacts" }));
  expect(await screen.findByRole("button", { name: "samples.json" })).toBeVisible();
  expect(screen.getAllByRole("link", { name: "Download" })[0]).toHaveAttribute(
    "href", "/api/runs/" + run.run_id + "/artifacts/artifact-id",
  );
  expect(fetch.mock.calls.map(([path]) => path)).toEqual(["/api/runs", "/api/runs/" + run.run_id + "/artifacts"]);
});

it("views text and JSON artifacts inline when clicking the filename and blocks binary previews", async () => {
  const fetch = page([{ ...run, ended: true, state: "completed", hand: null, attachable: false }], id);
  fireEvent.click(await screen.findByRole("button", { name: "Artifacts" }));
  fireEvent.click(await screen.findByRole("button", { name: "samples.json" }));

  const viewer = await screen.findByLabelText("Contents of samples.json");
  expect(viewer.textContent).toContain('"delta_us": 33.49');
  expect(viewer.textContent).toContain("<img onerror=alert(1)>");
  expect(fetch.mock.calls.some(([path]) => path === "/api/runs/" + run.run_id + "/artifacts/artifact-id")).toBe(true);

  fireEvent.click(screen.getByRole("button", { name: "Raw" }));
  expect(viewer.textContent).toBe('{"delta_us":33.49,"html":"<img onerror=alert(1)>"}');

  fireEvent.click(screen.getByRole("button", { name: "Files" }));
  fireEvent.click(await screen.findByRole("button", { name: "archive.tar.gz" }));
  expect(await screen.findByText(/Binary file cannot be previewed inline/)).toBeVisible();
});

it("shows a member the thread without fetching job output", async () => {
  const fetch = page([{ ...run, owner: false, attachable: false }], id + "#stop");
  expect(await screen.findByText("Channel view")).toBeVisible();
  expect(screen.queryByText("Terminal")).toBeNull();
  expect(screen.queryByText("Stop")).toBeNull();
  expect(fetch).toHaveBeenCalledTimes(1);
});

it("lets a channel member choose either terminal without polling output or offering Stop", async () => {
  const fetch = page([{ ...run, owner: false }], id + "#output", opener);
  expect(await screen.findByText("Channel terminal available")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Artifacts" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
  expect(intent("#stop", { ...run, owner: false })).toBe("expired");
  fireEvent.click(screen.getByRole("button", { name: "Terminal" }));
  expect(await screen.findByText("Open a shared shell?")).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  fireEvent.click(screen.getByRole("button", { name: "Open in Terminal App" }));
  expect(await screen.findByText(`centaur attach ${run.run_id} --hand ${run.hand}`)).toBeVisible();
  expect(fetch).toHaveBeenCalledTimes(1);
});

it("never substitutes the first run for a stale deep link", async () => {
  const fetch = page([run], "/runs/00000000-0000-0000-0000-000000000000#terminal-" + run.hand);
  expect(await screen.findByText("Run unavailable")).toBeVisible();
  expect(fetch).toHaveBeenCalledTimes(1);
});
