# Lepton AI

## Summary

**Status: defunct as an independent provider. Do not integrate.**

- Lepton AI was taken over by NVIDIA, and its product now lives on as **NVIDIA
  DGX Cloud Lepton**, a GPU compute marketplace. `https://lepton.ai` now
  answers with HTTP 301 to
  `https://www.nvidia.com/en-us/data-center/dgx-cloud-lepton/` (observed
  2026-12-18).
- NVIDIA's announcement of DGX Cloud Lepton:
  https://nvidianews.nvidia.com/news/nvidia-announces-dgx-cloud-lepton-to-connect-developers-to-nvidias-global-compute-ecosystem
  (checked 2026-12-18). That press release does not itself describe the
  acquisition terms. No NVIDIA acquisition press release was found:
  **unconfirmed** as to the formal deal.
- NVIDIA's product page sends developers who want serverless endpoints to
  build.nvidia.com: "Start building with instant access to NVIDIA's
  accelerated APIs at build.nvidia.com—including serverless endpoints ...".
  It also says "When it's time to scale, NVIDIA DGX Cloud Lepton powers
  seamless customization and deployment". Source:
  https://www.nvidia.com/en-us/data-center/dgx-cloud-lepton/ (checked 2026-12-18)
- The legacy Lepton serverless inference hosts do not answer:
  - `dashboard.lepton.ai` gave no response.
  - A legacy `*.lepton.run` model URL returned HTTP 530.

  Observed 2026-12-18. This is direct observation, not an official shutdown
  notice. No official deprecation notice for the legacy serverless API was
  found: **unconfirmed**.

## Authentication

Legacy Lepton API: not researched further, because the service is gone.

DGX Cloud Lepton endpoints are **user-deployed** (from NVIDIA NIM or custom
images). They are protected by per-endpoint access tokens generated or set by
the user. Sources:
https://docs.nvidia.com/dgx-cloud/lepton/features/endpoints/configurations/,
https://docs.nvidia.com/dgx-cloud/lepton/reference/cli/lep_endpoint/index.html
(checked 2026-12-18; summarised from search results; page details
**unconfirmed**)

## Base URL and endpoints

There is no fixed public base URL. Each DGX Cloud Lepton endpoint gets its own
URL when the user deploys it. NIM-based LLM endpoints typically expose an
OpenAI-compatible server, but the exact path depends on the image:
**unconfirmed**. Source:
https://docs.nvidia.com/dgx-cloud/lepton/features/endpoints/create-from-nim/
(checked 2026-12-18)

## OpenAI compatibility

Not applicable to a shared service. A user-deployed NIM or vLLM endpoint
usually speaks OpenAI Chat Completions (**unconfirmed** per image).

## Model discovery

Not applicable: there is no shared model catalogue API. A self-deployed
OpenAI-compatible server would expose its own `/v1/models`.

## Capabilities

Not applicable: these depend on the model the user deploys.

## Pricing and free tier

DGX Cloud Lepton bills GPU capacity, not tokens. No pay-per-token serverless
LLM offering was found under the Lepton name. No free tier was found.
Source: https://www.nvidia.com/en-us/data-center/dgx-cloud-lepton/ (checked 2026-12-18)

## Rate limits and usage info

Not applicable.

## Status page

None found for the legacy service.

## SDK

The `leptonai` Python SDK and `lep` CLI are now documented under NVIDIA:
https://docs.nvidia.com/dgx-cloud/lepton/reference/api/index.html (checked
2026-12-18). They manage deployments, not a shared inference API.

## Integration notes for AmericanAI

- **Recommendation: do not add a `Lepton` provider kind.** There is no shared,
  per-token API with a stable base URL to point at.
- A user who deploys their own model on DGX Cloud Lepton can already add it
  through **Custom (OpenAI-compatible)**, with the endpoint URL and its access
  token as the API key, assuming the image serves `/v1/chat/completions` and
  `/v1/models` (**unconfirmed** per image).
- NVIDIA's hosted serverless APIs (build.nvidia.com) are a separate product
  and would need their own research and catalogue entry; they are outside
  this note.
- `FailureClass`: n/a. For Custom endpoints the generic `from_http` mapping
  applies.
