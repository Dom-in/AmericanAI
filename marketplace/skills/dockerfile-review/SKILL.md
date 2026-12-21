---
name: dockerfile-review
description: Review a Dockerfile or container build for image size, build speed, reproducibility and safe defaults, and propose a corrected file with the reason for each change. Use when a container image is new or slow to build, too large, runs as root, or before it goes to production.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: coding
  display-name: "Dockerfile review"
  never: "Never builds, pushes or deploys an image, and never copies credentials into a file or a build argument. It proposes a corrected file for a person to build and test."
---

# Dockerfile review

Read the Dockerfile, the `.dockerignore`, and how the image is started (compose
file, deployment file or the start command). A finding needs the line it is on.

## 1. What runs and why

Write in two lines: what the container does, and what it needs at run time
(language runtime, system libraries, ports, files it writes). Everything else in
the final image is a candidate for removal.

## 2. Go through these, in order of harm

**Secrets**
- Keys and other private files added with `COPY`, or values set with `ENV` or
  `ARG`, stay readable in the image history, even when a later step deletes them.
  The fix is a build secret mount or run-time configuration, not `rm`.
- `.dockerignore` must keep out `.env`, `.git`, local key files and build output.

**Who runs it**
- No `USER` line means the process runs as root. Add a user with a fixed id and
  give it only the folders it writes.
- Ports below 1024 need root privileges; use a higher port inside the container.

**Base image**
- `latest` or no tag means a different image on every build. Pin a version tag;
  for strict reproducibility pin the digest as well and note how it is updated.
- Prefer a small official base that still has what the program needs. A smaller
  base that breaks name resolution or time zones is not a win; say what to test.

**Size and speed**
- Multi-stage: compilers, package caches and test tools belong in a build stage,
  and only the result is copied into the final stage.
- Order steps from least to most often changed: system packages, then the
  dependency manifest and install, then the source. Copying all source before
  installing dependencies throws the cache away on every edit.
- Install and clean package caches in the same `RUN` step, or they stay in a
  layer.
- Install only what is needed: no recommended extras, no editors, no `curl`
  unless the program uses it.

**Running well**
- Use the exec form `CMD ["app", "--flag"]` so the process gets stop signals.
- A `HEALTHCHECK` or the platform's own check that tests the real service, not
  only that the process exists.
- Logs to standard output, not to files inside the container.
- Time zone, locale and file permissions set on purpose, not by accident.

## 3. The corrected file

Write the full proposed Dockerfile. Above each changed block, a short comment
with the reason. Keep the original's behaviour: same entry point, same ports,
same environment names, unless a change is the point and is listed.

## 4. How to prove it

List the commands for a person to run, for example:

1. Build the old and the new image; compare size and build time.
2. Change one source file and build again; the dependency step must come from
   cache.
3. Start the new image and run the program's own smoke test.
4. Check the user inside: it must not be root.
5. Look at the image history for any secret.

Do not report numbers you did not measure. "Expected smaller" is fine; "60%
smaller" needs a build.

## Hand over

Findings by harm with line numbers, the proposed file, the proof steps, and the
open questions, such as which system libraries the program needs.
