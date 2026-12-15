# On-demand Hands

An empty `hands.profiles` keeps the warm pool as-is. For a cold Hand, configure
a profile on the API server and a node pool labelled and tainted with its
`workload-type` and the `NoSchedule` effect. The following example uses the
Rust variant published by the Sigma Prime release workflow.

```yaml
hands:
  profiles:
    performance:
      role: builder
      workloadType: hand-performance
      image: ghcr.io/sigp/centaur/centaur-hand:rust-<full-release-sha>
      resources:
        requests: {cpu: "14", memory: 48Gi, ephemeral-storage: 60Gi}
        limits: {cpu: "14", memory: 48Gi, ephemeral-storage: 90Gi}
      maxConcurrent: 2
      maxStartsPerDay: 4
      maxSeconds: 43200
```

An optional `docker` block (`image` and `resources`) attaches an unprivileged
Docker-in-Docker sidecar to that profile's pod with `hostUsers: false` (requires
Kubernetes user namespaces on the target node pool), mounts an ephemeral volume
at `/var/lib/docker`, and sets `DOCKER_HOST=tcp://127.0.0.1:2375` on the Hand
container while keeping the Hand container itself non-root with all capabilities
dropped.

Call `centaur_hand_checkout` with `{"profile":"performance"}` on a fresh
thread. The API checks the signed principal's current role by foreign ID.
Repeat checkout on the same thread while provisioning. An unclaimed
reservation expires after 20 minutes. The profile counts admissions per UTC day
including failed pod starts. Concurrent reservations count against the global
Hand cap. The absolute deadline includes provisioning and cannot be extended.
The normal idle lease still applies. Save results outside the pod before the
workflow finishes. The workspace is disposable.

To launch a durable workflow from a direct Mattermost mention, configure
`MATTERMOSTBOT_WORKFLOW_COMMANDS` on the bot with a JSON array such as
`[{"channel":"channelid","command":"optimize","workflow":"builder_optimize"}]`.
Only the named channel can launch that command. Use a new top-level post
`@centaur !optimize <goal>`. Reply `@centaur !optimize status` in the
same thread to see the workflow and current Hand without using the lease.
The original author can reply `@centaur !optimize stop` to cancel. The
[bot guide](../../services/mattermostbot/README.md#workflow-commands)
describes the limits and warnings. Restrict the workflow's starters
to ingress and verify the destination in its handler.
