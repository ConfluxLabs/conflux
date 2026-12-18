# Choose the model weights your team can use

## Set license rules first

**Resources → Model licenses** controls this computer. **Projects → Project model licenses** controls the shared project. Choose **MIT only** for an exact MIT requirement, select individual licenses, or choose **Clear all** to exclude every local model in that scope.

Both lists must allow the weights. If the computer allows MIT and Apache-2.0 and a project allows only MIT, a cached Apache-2.0 model cannot take work for that project. If another computer joins, the same signed project rule applies there alongside its owner’s rules. A project cannot broaden a computer’s permissions.

| Decision | What changes |
| --- | --- |
| Computer | Local import, provisioning, diagnostic tests, recommendations and execution follow the new list. Disallowed local workers are interrupted. Cached files stay on disk. |
| Project | The authorized publisher creates a signed specification revision. Review each device’s enrollment again. Earlier approvals do not automatically carry over. |
| New project | Choose licenses during setup or include `allowed_model_licenses` in the specification. An explicit empty array disables all local weights. |
| Hosted provider | The project still controls eligible providers. Provider terms, access and billing are separate from these weight checks. |

New computers and projects without an explicit list default to **Apache-2.0** and **MIT**. The other available identifiers are **BSD-2-Clause**, **BSD-3-Clause**, **ISC**, **CC0-1.0**, **CC-BY-4.0** and **CC-BY-NC-4.0**. The last one is [noncommercial](https://creativecommons.org/licenses/by-nc/4.0/). Leave it unselected for commercial work. Each entry is an exact identifier. No wildcard, license family or fallback broadens a selection.

An identifier alone cannot establish provenance, commercial rights or what terms apply to your use, data or outputs. Review the original model card, weight terms, notices and any applicable upstream conditions. If you need a license the control cannot identify, keep those weights out of the project until you have reviewed them. A trusted peer’s administrator can misreport what runs on that device. Choose peers accordingly.

## Bring an Ollama model into Rust

1. Open **Resources → Import from Ollama**. Choose **Scan Ollama library** or **Choose models folder**. Select the folder containing the manifests and blobs. The daemon looks for `OLLAMA_MODELS`, then `~/.ollama/models`, then the [Linux service location](https://docs.ollama.com/faq#where-are-models-stored) if present.
2. Choose the exact local tag. Check its architecture, memory estimate, weight size, SHA-256 and identified license. **Read license text** displays the manifest’s verified terms when available. Unavailable tags include a reason.
3. After reviewing the source and license, confirm your intended use and choose **Import**. Conflux checks the manifest, sizes and full weight hash before admitting the copy to the local cache. A changed tag needs a fresh scan. You can cancel during the copy.
4. Choose **Test in Rust** for a short CPU check with a fixed prompt. The check uses no project data. It can use resources immediately. A reply proves that the local worker can load the model and generate a structured response. Judge its coding and review quality separately.
5. Open **Choose project roles** and review the capabilities, repository access and machine limits before enrolling the model. You can also import from **Set up local model → One model**. Import and testing alone grant no project permissions.

Ollama can stay closed. Conflux uses the existing GGUF format directly in its restricted [mistral.rs worker](../workers/inference). It copies weights into its own cache. It does not run an Ollama service, use an account, execute a Modelfile, carry over system prompts, install model-supplied programs or change your Ollama library. If the original library moves, a verified copy can still run. Re-import missing local weights from a trusted copy.

The device signs a local receipt for the selected weight digest, metadata, license evidence and manifest. A different tag for the same bytes reuses the weight identity. Exact matches to the bundled catalog keep their original capabilities. For other imports the shared model identifier uses the architecture and a digest prefix. Local aliases, manifest paths, receipts and license files stay on the importing device. Shared agent records include the model identifier, family and declared weight license. Each peer needs its own permitted copy.

## Compatibility

This version accepts a single local text GGUF v2 or v3 with a supported embedded tokenizer and chat template. It checks the architecture tags `llama`, `mistral3`, `phi2`, `phi3`, `qwen2`, `qwen3`, `qwen3moe` and `starcoder2`. The context allowance is at most 8,192 tokens. The first scan checks metadata, tensor descriptors and estimated capacity. Individual quantizations and tokenizer layouts can still fail the native test.

| If you see | What to check |
| --- | --- |
| No local weights or multiple variants | Select one downloaded tag for one standalone quantization. A hosted-only tag cannot be imported. |
| Projector, adapter, separate tensors or embedding model | Choose a standalone text chat GGUF with its tokenizer and template in the file. |
| Missing, conflicting or unidentified terms | Review the original distribution. For an import outside the signed catalog the manifest needs complete recognizable license text. A tag, URL or SPDX label alone is insufficient. |
| License blocked | Check both the computer and project lists. A private diagnostic follows the computer’s policy. |
| Memory or storage | Allow room for the model, context, worker, guest and owner reserves. Choose smaller weights if necessary. |
| Digest or metadata changed | Inspect the source and rescan. Conflux never follows a new tag silently. |

Text matching uses [SPDX license-list-data v3.25.0](https://github.com/spdx/license-list-data/tree/v3.25.0/text) with whitespace normalization and a small set of recognized notice formats. Some valid variants, combined expressions, translations and custom model licenses will be declined. The comparison checks supplied terms. A mislabeled artifact can still be misrepresented by its distributor. Only use libraries you trust. An explicit project list also requires a license declaration for older local agents. Reconnect them using an updated worker.

## Slow local responses

A local model has up to ten minutes after loading to start answering. When it sends a valid text fragment, the worker can wait up to 90 seconds from that fragment if this extends the original deadline. Generation always stops after 15 minutes. An incomplete stream cannot supply a result or approve a change. These timers apply only to local generation. Activity, CPU, memory, thermal and cancellation controls can interrupt it sooner.

## Headless setup

With the node running, inspect the current settings. For each change, use the `expected` value for that scope. Each set command replaces the whole list.

```sh
confluxd licenses show
confluxd licenses set --expected "$COMPUTER_REV" --allow MIT --allow Apache-2.0
confluxd licenses show --project "$PROJECT"
confluxd licenses set --project "$PROJECT" --expected "$PROJECT_REV" --allow MIT
```

Use `--deny-all` in place of the `--allow` options to exclude all open weights. For a local tag, use the exact `reference` and `expected` from the scan. The import approval fingerprint includes more than the file digest. Run the import only if the reviewed terms permit your intended use.

```sh
confluxd ollama list --library "$LIBRARY"
confluxd ollama terms "$TAG" --library "$LIBRARY" --expected "$PIN"
confluxd ollama import "$TAG" --library "$LIBRARY" --expected "$PIN" --accept-license
confluxd ollama imported
confluxd ollama test "$MODEL_ID"
```

The optional `--quota-mib` adds a size ceiling to one import. The node also checks the owner’s free-space reserve. There is a limit of 128 imported model identities per profile. See [project enrollment](operations.md#headless-enrollment) to grant specific roles and [project focus](focus.md) to divide starts across projects.
