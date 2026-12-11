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
`@centaur !optimize <goal>` and reply `@centaur !optimize stop` as the
original author to request cancellation. Restrict the workflow's starters
to ingress and verify the destination in its handler.
