# syntax=docker/dockerfile:1
#
# The repo-cache DaemonSet runs only repo_cache_sync.py, which needs Python's
# standard library and git. Its own image keeps the multi-gigabyte agent image
# off the nodes that run nothing else from it. sigp-release tags this image by
# the hash of this file and the script (chart-images.sh repo-cache-tag), so a
# release that changes neither reuses the image and doesn't roll the DaemonSet.
FROM python:3.13-slim@sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates git \
    && rm -rf /var/lib/apt/lists/*

COPY --chmod=755 services/sandbox/repo_cache_sync.py /usr/local/bin/repo-cache-sync
