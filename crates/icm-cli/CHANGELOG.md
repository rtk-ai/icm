# Changelog

## [0.11.13](https://github.com/rtk-ai/icm/compare/icm-v0.11.12...icm-v0.11.13) (2026-12-26)


### Features

* **compress:** add extractive context compressor (LLMLingua-2 ONNX + heuristic fallback) ([#620](https://github.com/rtk-ai/icm/issues/620)) ([380cb21](https://github.com/rtk-ai/icm/commit/380cb21c10a037691e8aa437741226e3aba8e406))
* **models:** add hardware detection in init, full verified catalog with CPU/macOS/NVIDIA ratings, and local bench ([#622](https://github.com/rtk-ai/icm/issues/622)) ([e29c89d](https://github.com/rtk-ai/icm/commit/e29c89d6283fe407192b8b0d5deee04b9e26f7d1))
* **models:** add local ONNX model manager CLI and interactive TUI tab ([#621](https://github.com/rtk-ai/icm/issues/621)) ([18bf3e0](https://github.com/rtk-ai/icm/commit/18bf3e005f22b71e77685f710632b7cc7eb9cd68))
* **recall:** add local ONNX cross-encoder reranker via fastembed ([a00dbde](https://github.com/rtk-ai/icm/commit/a00dbdebb1f3b023228d7c080f9a0ec1623b601a))
* **recall:** add local ONNX cross-encoder reranker via fastembed ([2acb234](https://github.com/rtk-ai/icm/commit/2acb2348fec63601dd062ae6aa9c7b7e0b87d372))
* **recall:** fuse arms on rank and relative score, faster start, bounded long queries ([9e449bd](https://github.com/rtk-ai/icm/commit/9e449bd964fb0eca9ee6f046d8ee6aca5cb54ab3))
* **recall:** fuse the arms on rank and relative score ([84c4dae](https://github.com/rtk-ai/icm/commit/84c4dae3afea4e8baa282dc0e94d2eef78248d92))
* **recall:** match other forms of a word, keep facts stated in lists ([09f7ec6](https://github.com/rtk-ai/icm/commit/09f7ec6a19c04dc1e4cae866041bda3ae7e8fbe2))
* **recall:** match other forms of a word, keep facts stated in lists ([3c8a4a2](https://github.com/rtk-ai/icm/commit/3c8a4a2b841b1e216bded30491a9cc940a6a6a96))


### Performance Improvements

* **store:** stop scanning memories at every start, bound the substring fallback ([6eb636e](https://github.com/rtk-ai/icm/commit/6eb636ebe483ba073a98dbcb0c78e30ed5b19be1))

## [0.11.12](https://github.com/rtk-ai/icm/compare/icm-v0.11.11...icm-v0.11.12) (2026-12-23)


### Features

* **init:** add antigravity integration support ([631ff8f](https://github.com/rtk-ai/icm/commit/631ff8fdb5a1a7b3e566658c1b72e51f56f4d42e))
* **init:** add antigravity integration support ([fcf4ed3](https://github.com/rtk-ai/icm/commit/fcf4ed3068671eb1b3c6538171f8514200e6054c)), closes [#540](https://github.com/rtk-ai/icm/issues/540)
* **init:** add droid, trae, kimi, and cline/kilocode rules for rtk parity ([a5a0e55](https://github.com/rtk-ai/icm/commit/a5a0e55ccc8864f63f4042a71db6203e1af60895))
* **init:** add droid, trae, kimi, and cline/kilocode rules for rtk parity ([9c4c29a](https://github.com/rtk-ai/icm/commit/9c4c29a84fc163f15992c4daa43ce91913a36537))
* **init:** add Hermes Agent plugin support ([62c7e5d](https://github.com/rtk-ai/icm/commit/62c7e5d4006c6b8d632aa0ef1fa8415e50a8e447))
* **init:** add Hermes Agent plugin support ([6f296fd](https://github.com/rtk-ai/icm/commit/6f296fdad82a47d4f937a51e20d1673a0b12fe61)), closes [#552](https://github.com/rtk-ai/icm/issues/552)


### Bug Fixes

* **embeddings:** preserve underlying error cause on model download failure ([28a8212](https://github.com/rtk-ai/icm/commit/28a8212703edcd623b9609c71ab7169f9c632db8))
* **embeddings:** preserve underlying error cause on model download failure ([455646c](https://github.com/rtk-ai/icm/commit/455646c131b3cb957ef4a4f23604685455a43ace)), closes [#568](https://github.com/rtk-ai/icm/issues/568)
* **extract:** label pending extraction memories and filter fallback junk ([0a3eca7](https://github.com/rtk-ai/icm/commit/0a3eca73655eeb8c0f9afea6180c55acc0156e03))
* **extract:** label pending extraction memories and filter fallback junk ([97addff](https://github.com/rtk-ai/icm/commit/97addff9cb9c184131a213540659f35d887cd046)), closes [#572](https://github.com/rtk-ai/icm/issues/572)
* **init:** omit unsupported icm hook pre from Codex hooks ([68c3e85](https://github.com/rtk-ai/icm/commit/68c3e857b55aaa35ac88abbed96d571e0cde99cb))
* **init:** omit unsupported icm hook pre from Codex hooks ([3bc4873](https://github.com/rtk-ai/icm/commit/3bc4873d167db901b81bce88ae6901976b909d7b)), closes [#569](https://github.com/rtk-ai/icm/issues/569)
* **transcript:** add prune command and optimize session existence check ([ee4ac00](https://github.com/rtk-ai/icm/commit/ee4ac0047c03994a66e2e016ed96e77eaff2d6d1))
* **transcript:** add prune command and show real session_log errors ([3a61624](https://github.com/rtk-ai/icm/commit/3a616247d8253dd5f0dc73c7644b7aedae6f3925)), closes [#571](https://github.com/rtk-ai/icm/issues/571)


### Performance Improvements

* **recall:** avoid per-row allocations in TOON rendering and cost estimation ([1281cc2](https://github.com/rtk-ai/icm/commit/1281cc2b80aa8e44f73fdcab5110710fe31cfa7c))
* **recall:** avoid per-row allocations in TOON rendering and cost estimation ([593fb2a](https://github.com/rtk-ai/icm/commit/593fb2aecc4e8ca3b2bf2a21d26b37dba4c874b6))
* **store,mcp:** batch tool_health query and wrap transcript writes ([866cc8e](https://github.com/rtk-ai/icm/commit/866cc8e7e97a2ba6b664a727813e97ede7eaea40))
* **store,mcp:** batch tool_health query and wrap transcript writes ([c656ab8](https://github.com/rtk-ai/icm/commit/c656ab84e2b5e17072f80cca1550a3947c930a93))
* **store:** eliminate per-open blob scan and add transcript indexes ([98c2fd2](https://github.com/rtk-ai/icm/commit/98c2fd231d695a156b89179fb60946e64fecea39))
* **store:** eliminate per-open blob scan and add transcript indexes ([079de63](https://github.com/rtk-ai/icm/commit/079de63182d877362de93ecbce01ca9464ce3197))

## [0.11.11](https://github.com/rtk-ai/icm/compare/icm-v0.11.10...icm-v0.11.11) (2026-12-23)


### Bug Fixes

* **deps:** enable fancy-regex and rustls ort backend for fastembed 7.8 ([4405f4f](https://github.com/rtk-ai/icm/commit/4405f4f36d7c5d293870b5ef9a539223a2a5dac7))
* **deps:** pin fastembed to =7.1.1 to keep ort-sys 2.0.0-rc.13 ([de134f4](https://github.com/rtk-ai/icm/commit/de134f42b8b8496c9846edbe9cef2af7d1ab6cb7))
* **init:** keep --per-project writes inside the project ([a5915e9](https://github.com/rtk-ai/icm/commit/a5915e9f251c04842fbf824f28fc19180882ae94))
* **mcp:** say when max_tokens leaves recall matches out ([86fd444](https://github.com/rtk-ai/icm/commit/86fd444472c41ce776f2bdf6ce66cb1a7c390e12))
* **mcp:** say when max_tokens leaves recall matches out ([2ef8458](https://github.com/rtk-ai/icm/commit/2ef8458553a69a1e70ef8489603f5d448ddecf64))
* **opencode:** run icm by its full path from the plugins ([3d85d0f](https://github.com/rtk-ai/icm/commit/3d85d0f062321eec72c3125899b29fe2916856f4))
* three security follow-ups (per-project init links, linked binary detection, OpenCode plugins) ([834ddb7](https://github.com/rtk-ai/icm/commit/834ddb77345d1e66e3166c9ec3219c9dcbf0f957))
* **upgrade:** classify a linked binary by where it really is ([6127206](https://github.com/rtk-ai/icm/commit/6127206a712d3228a2118f0b35b50ef0260f3fc3))

## [0.11.10](https://github.com/rtk-ai/icm/compare/icm-v0.11.9...icm-v0.11.10) (2026-12-18)


### Bug Fixes

* **uninstall:** never write through an entry already at the temp file name ([a5517fd](https://github.com/rtk-ai/icm/commit/a5517fd0b08d1f203e8dece8db8d0d3a5720a13b))
* **uninstall:** never write through an entry already at the temp file name ([5dd3853](https://github.com/rtk-ai/icm/commit/5dd38532073f4d80bea1ebe3a03a808b013214a9))
* **uninstall:** recognise a taken temp name whatever error the system reports ([4958175](https://github.com/rtk-ai/icm/commit/4958175b39106fad5ec3a53242e2516ffae538f7))

## [0.11.9](https://github.com/rtk-ai/icm/compare/icm-v0.11.8...icm-v0.11.9) (2026-12-18)


### Features

* **cli:** automatic update, off by default ([e0155a7](https://github.com/rtk-ai/icm/commit/e0155a71be0ed786dbeb9fe89531e9efd25e85fa))
* **cli:** automatic update, off by default ([a613c18](https://github.com/rtk-ai/icm/commit/a613c188be039bf6f0cee310efecaa6ae72a01c1))

## [0.11.8](https://github.com/rtk-ai/icm/compare/icm-v0.11.7...icm-v0.11.8) (2026-12-17)


### Bug Fixes

* **cli:** keep a project's database files and root inside the project ([0aec92f](https://github.com/rtk-ai/icm/commit/0aec92f4dc15ee648126beab9b56e97d2999f453))
* **embeddings:** keep the Hugging Face token off the redirect's host ([3e16cd7](https://github.com/rtk-ai/icm/commit/3e16cd745549e56e7be236482d1b2363769acc28))
* **hooks:** auto-allow only memory commands, trust a project's .icm/ explicitly ([7a0f3e4](https://github.com/rtk-ai/icm/commit/7a0f3e4233ec1b3259aec073f36b798985533e72))
* **hooks:** refuse the cmd.exe caret in auto-allowed commands ([d369025](https://github.com/rtk-ai/icm/commit/d36902539c00898cefd669d539cb3d0957693912))
* **opensearch:** guard every document id that reaches a request path ([1530f4e](https://github.com/rtk-ai/icm/commit/1530f4ef998ff2d4e5b5c48b8e3a70c4773c9e14))
* **opensearch:** refuse '.' and '..' as document ids ([1066c1e](https://github.com/rtk-ai/icm/commit/1066c1e32dd28a548eca08405739666cee653f9b))
* **security:** harden the auto-allow hook and project-local databases (0.11.7 audit) ([ec23052](https://github.com/rtk-ai/icm/commit/ec23052ec9fea1af511b13cd208a3734f4f02562))
* **summarizer:** run the codex and gemini workers isolated ([df17d31](https://github.com/rtk-ai/icm/commit/df17d315ff248097f57feb4e2145b9fcbb7e4c96))
* **web:** close the open redirect after dashboard login ([201f17c](https://github.com/rtk-ai/icm/commit/201f17ced7117d01023bed7f39197f756f23734a))

## [0.11.7](https://github.com/rtk-ai/icm/compare/icm-v0.11.6...icm-v0.11.7) (2026-12-17)


### Features

* **cli:** add icm topic merge and icm topic rename ([ab8522f](https://github.com/rtk-ai/icm/commit/ab8522f421f1c43b434bfb11a3f9c34d9d7b34d7))
* **hook:** no recall on short prompts, no memory injected twice in a session ([aa4bf1f](https://github.com/rtk-ai/icm/commit/aa4bf1f3104b79c9504ce2eed73ef11dc1cf5a42))
* **memoir:** link provenance and invalidation history ([67c7366](https://github.com/rtk-ai/icm/commit/67c73665ed92293428a4988318e78e6f4ee9c24e))
* **memoir:** optional per-memoir ontology for concept types and relations ([62c2686](https://github.com/rtk-ai/icm/commit/62c2686440f9d82bd922a10ffdf1ceb64d64c137))
* **memoir:** show a concept's facts in inspect ([964aba6](https://github.com/rtk-ai/icm/commit/964aba660084a0dc02c03c0b6a912c4e327e798f))
* **recall:** optional Jev reranking for `icm recall` ([cb351af](https://github.com/rtk-ai/icm/commit/cb351af9150bc347423fc9825c20abeeb9a5fcab))
* **recall:** optional memoir concept context ([8d5d994](https://github.com/rtk-ai/icm/commit/8d5d9948448a90efd9196c25854827527ca428a1))
* **serve:** Agent Memory Leaderboard API ([91b8188](https://github.com/rtk-ai/icm/commit/91b8188534f31e591ab69bd0ff552226776b571d))


### Bug Fixes

* **cli:** avoid panics when truncating display strings ([d342a7c](https://github.com/rtk-ai/icm/commit/d342a7c361de6d1e7f707520c6ade1f6822fa8f6))
* **cli:** fold duplicates and handle case-variant topics in topic merge ([d66e4c0](https://github.com/rtk-ai/icm/commit/d66e4c07d471c4220e213c99f3a1c7a02e537598))
* **embeddings:** resolve quantized fastembed model variants deterministically ([9be2b03](https://github.com/rtk-ai/icm/commit/9be2b039a87495ba223972599e19d2d2a4b62bfa))
* **embeddings:** resolve quantized fastembed model variants deterministically ([1a79e14](https://github.com/rtk-ai/icm/commit/1a79e14786d09b6d0129063e98d8fb6e1973bffa))
* **hook:** count CJK characters as words, mark only rendered memories as seen ([c8d73cc](https://github.com/rtk-ai/icm/commit/c8d73cce6d7d945cbac2c83442c5186e846ebd0c))
* **memoir:** cap concept facts and log a failed facts lookup ([4e31302](https://github.com/rtk-ai/icm/commit/4e31302fffb78899beab789877bcc5fc8b8d8529))
* **memoir:** keep link history on re-assert and migrate v2 databases ([e134d75](https://github.com/rtk-ai/icm/commit/e134d757606340650d301b729c143e0adfba24e7))
* **memoir:** migrate ontology on v2 databases and reject corrupt ontology JSON ([e04f3b8](https://github.com/rtk-ai/icm/commit/e04f3b86c7ae76ba5449e092075b79f4f1bd2018))
* **opencode:** drop the unsupported --project flag from the V1 plugin's recall-project too ([5c005d9](https://github.com/rtk-ai/icm/commit/5c005d94836b058e071f669f13c8ba81d03b3a62))
* **opencode:** remove unsupported project flag from recall-project ([e5f7f0d](https://github.com/rtk-ai/icm/commit/e5f7f0dec001ba988cd0e9ed953912cdc692785f))
* **opencode:** remove unsupported project flag from recall-project ([675fcb3](https://github.com/rtk-ai/icm/commit/675fcb3c1e6d752bb69d8866b46c4dcc21b69731))
* **patterns:** name a keyword-less pattern without slicing its id by bytes ([188c29e](https://github.com/rtk-ai/icm/commit/188c29e5df193184676219caf412d5f47c7330de))
* **recall:** cap concept context size and drop stop words in rank_concepts ([3c0a87d](https://github.com/rtk-ai/icm/commit/3c0a87dee9ef28d779ae3b751ec89ee8b6e6b72e))
* **recall:** count access once and fall back cleanly when reranking fails ([d93458a](https://github.com/rtk-ai/icm/commit/d93458a00c7d0ae141ca3878fb99fb156eea1877))
* **recall:** fuse Korean substring matches with the ranked hits ([be51110](https://github.com/rtk-ai/icm/commit/be51110f9811020235dc052bbebbdfd31b838098))
* **recall:** log errors that recall and search drop ([2fef932](https://github.com/rtk-ai/icm/commit/2fef932ec3b07d9b1fe01326a0de99039894d86e))
* **serve:** cap and harden the Agent Memory Leaderboard API ([3ad57d3](https://github.com/rtk-ai/icm/commit/3ad57d37e0d2192cbc59db86c6d94c0b0029e62f))
* **store:** log search rows that fail to decode ([fd13a6c](https://github.com/rtk-ai/icm/commit/fd13a6ce9aa1c6ea762acc7f7f23d3f1c2b25053))

## [0.11.6](https://github.com/rtk-ai/icm/compare/icm-v0.11.5...icm-v0.11.6) (2026-11-25)


### Features

* **hooks:** keyword pass over the agent's last turn on each prompt ([2dd92c3](https://github.com/rtk-ai/icm/commit/2dd92c3763bfbd7a60c0681f075fdd3c661e2f92))
* **hooks:** keyword pass over the agent's last turn on each prompt ([d98a486](https://github.com/rtk-ai/icm/commit/d98a486ed910d04b621a7427169c0a138f72a8e1))
* **serve:** HTTPS and hardening for icm serve --http ([856b31a](https://github.com/rtk-ai/icm/commit/856b31a2b3f3ea5ea91cc072bc9b6accd68f6bb3))
* **serve:** HTTPS for icm serve --http ([d909052](https://github.com/rtk-ai/icm/commit/d9090529dc02bae4a9a9b71c345e92924ce77904))


### Bug Fixes

* **embeddings:** download onnxruntime from NuGet, GitHub releases are gone ([97f301e](https://github.com/rtk-ai/icm/commit/97f301e6f531b8e6f5255e548c81d26c2cf0c6cc))
* **embeddings:** download onnxruntime from NuGet, GitHub releases are gone ([9d1ca4a](https://github.com/rtk-ai/icm/commit/9d1ca4a6515f0d90fcf1ed6f3e0082c98004b71f)), closes [#562](https://github.com/rtk-ai/icm/issues/562)
* extraction limits, init flags, duplicate preferences, local auto fallback ([e5bda6c](https://github.com/rtk-ai/icm/commit/e5bda6c873e44007d93752ba21bf8b501dd26d4e))
* **extraction:** auto provider stays local under unrecognised agents ([6d5a8d2](https://github.com/rtk-ai/icm/commit/6d5a8d2fb337b9827436578cb34dbca0eb6075e7))
* honor extraction limits, persist init flags, no duplicate preferences ([e3f3db2](https://github.com/rtk-ai/icm/commit/e3f3db22d0efcfac27e141fa1cd98e87b9de2edb))
* **recall:** find Korean words with particles in the substring fallback ([6b175ca](https://github.com/rtk-ai/icm/commit/6b175cab3123bee4ece38f98b3af43c4c647f969))
* **recall:** find Korean words with particles in the substring fallback ([f518c29](https://github.com/rtk-ai/icm/commit/f518c299d0692f4426d559968ca9a5bcb926a608)), closes [#539](https://github.com/rtk-ai/icm/issues/539)
* **recall:** keep Korean substring matches when another word is ranked ([e77e202](https://github.com/rtk-ai/icm/commit/e77e2024e735b6df4a139188bc65726e2d126025)), closes [#539](https://github.com/rtk-ai/icm/issues/539)
* **serve:** harden icm serve --http for a public bind ([00952c2](https://github.com/rtk-ai/icm/commit/00952c2af0135e230324ec6a929441c4cb2d2eed))

## [0.11.5](https://github.com/rtk-ai/icm/compare/icm-v0.11.4...icm-v0.11.5) (2026-10-21)


### Features

* **cli:** add Mistral Vibe init integration ([4f99066](https://github.com/rtk-ai/icm/commit/4f990660371d2c0c307ef0553ad54bba151da363))
* **hooks:** extract facts from the conversation at compaction and session end ([399dff2](https://github.com/rtk-ai/icm/commit/399dff27c2ead32dc94bb7841f32e4b40489eccd))
* **hooks:** queue full conversation excerpts during the session ([3f36875](https://github.com/rtk-ai/icm/commit/3f368759206adffa35b2cb34c61e27623a0ee9f8))
* **hooks:** recall through a running icm serve --http when [recall] server_url is set ([68d0a36](https://github.com/rtk-ai/icm/commit/68d0a36f3efae5f0e9cc081351717f6b14a09f75))
* **recall:** return the raw relevance (bm25, similarity) beside the normalized score ([6984307](https://github.com/rtk-ai/icm/commit/69843076eff5d50dc28f87e20d93423b61713d58)), closes [#521](https://github.com/rtk-ai/icm/issues/521)
* **recall:** several queries in one call, ranked apart and merged ([115f8fa](https://github.com/rtk-ai/icm/commit/115f8facb5d8d343e9d083cbb25ddc8e6ee4ae14)), closes [#522](https://github.com/rtk-ai/icm/issues/522)


### Bug Fixes

* **cli:** quote the icm path in Mistral Vibe hooks for cmd.exe ([fa12c14](https://github.com/rtk-ai/icm/commit/fa12c144de55e954c4374ed27ae23b2fe2835b8a))
* **cli:** read Mistral Vibe's TOML files as documents ([8a44286](https://github.com/rtk-ai/icm/commit/8a44286be836dea9792053ba6825a514dbfb51c6))
* **config:** make conversation extraction opt-in, sizes in the TOML ([5c6112c](https://github.com/rtk-ai/icm/commit/5c6112c992fb3419eaec7a9a55b68d817401dab7))
* **embeddings:** download models from a Xet CDN without Content-Range ([#507](https://github.com/rtk-ai/icm/issues/507)) ([c50fae2](https://github.com/rtk-ai/icm/commit/c50fae2e4296cb3de66e40c972081aa4224aaed5))
* **embeddings:** restart a resumed download by reopening the file ([083854b](https://github.com/rtk-ai/icm/commit/083854b3fe57ed5807ad4abca064a6d09da357c2))
* **extract:** date distilled facts at their capture and record where they came from ([060f9a4](https://github.com/rtk-ai/icm/commit/060f9a4d3b1026f62a09209017e1c3d042eb935b)), closes [#520](https://github.com/rtk-ai/icm/issues/520)
* **extract:** store only list items from the extraction reply ([#509](https://github.com/rtk-ai/icm/issues/509)) ([bac5ea1](https://github.com/rtk-ai/icm/commit/bac5ea1cfefbeb6f12994d83cc67a5359d1ecf7b))
* **hooks:** honor [recall] enabled and limit in the prompt hook ([b0eda0a](https://github.com/rtk-ai/icm/commit/b0eda0a5b55524233458c6efddf92668157dd843))
* **hooks:** make in-session extraction opt-in ([cf48655](https://github.com/rtk-ai/icm/commit/cf48655005bbb13f316ff2f0a797c2c9cf7c19ad))
* **init:** install an OpenCode V2 plugin for OpenCode 2 ([1a77835](https://github.com/rtk-ai/icm/commit/1a77835bbbe1ca5401196e4bfcfb43b1a9788e0a)), closes [#516](https://github.com/rtk-ai/icm/issues/516)
* **install:** fall back to musl when the gnu archive is not published ([#477](https://github.com/rtk-ai/icm/issues/477)) ([dfe22a8](https://github.com/rtk-ai/icm/commit/dfe22a8009a35d87f7f437d38c1a367e5c66480e))
* **mcp:** answer each request on the protocol version it declares ([#432](https://github.com/rtk-ai/icm/issues/432)) ([0a7c58f](https://github.com/rtk-ai/icm/commit/0a7c58f5da6f32117e8029f7b3da83e7509d667b))
* **release:** ship LICENSE and third-party licenses, attribute benchmark data ([#514](https://github.com/rtk-ai/icm/issues/514)) ([12f2a10](https://github.com/rtk-ai/icm/commit/12f2a10f25c270a3098a0ad0dcfec7f053a656c4))

## [0.11.4](https://github.com/rtk-ai/icm/compare/icm-v0.11.3...icm-v0.11.4) (2026-10-08)


### Bug Fixes

* **deps:** release the dependency updates and their security fixes ([#503](https://github.com/rtk-ai/icm/issues/503)) ([f5ca48c](https://github.com/rtk-ai/icm/commit/f5ca48ca18e7557be6b2b396a7ad68cd6d057cba))

## [0.11.3](https://github.com/rtk-ai/icm/compare/icm-v0.11.2...icm-v0.11.3) (2026-10-08)


### Features

* **mcp:** give recalled memories their id and links, and a tool to follow them ([#498](https://github.com/rtk-ai/icm/issues/498)) ([61e54f3](https://github.com/rtk-ai/icm/commit/61e54f30be6a44c50fe0ae44a0357cb02634c9c4))


### Bug Fixes

* **summarizer,hook:** cheap claude worker and one briefing refresh per window ([#473](https://github.com/rtk-ai/icm/issues/473)) ([fc1daa5](https://github.com/rtk-ai/icm/commit/fc1daa50a62caf4dec6c73ca5fce610d8c3b182e))

## [0.11.2](https://github.com/rtk-ai/icm/compare/icm-v0.11.1...icm-v0.11.2) (2026-10-07)


### Bug Fixes

* **release:** count commits from every crate and version them together ([#493](https://github.com/rtk-ai/icm/issues/493)) ([d4be9fb](https://github.com/rtk-ai/icm/commit/d4be9fb52389783847dde01cc98660aff37a9147))
* **release:** keep Cargo.lock in step with the released version ([9da9bb9](https://github.com/rtk-ai/icm/commit/9da9bb92b9bea48d7957b935da08c95520461978))

## [0.11.1](https://github.com/rtk-ai/icm/compare/icm-v0.11.0...icm-v0.11.1) (2026-10-07)


### Bug Fixes

* **install:** the Windows installer runs from a file; correct next steps ([53fbeef](https://github.com/rtk-ai/icm/commit/53fbeefeabcf6de4d8b7b01c3604f5afcbbdbc23))
* **upgrade:** never replace a working binary with one that does not start ([3f0b86a](https://github.com/rtk-ai/icm/commit/3f0b86aba0ebd19264190144e1b8dcfdfe210288))
* **windows:** icm.exe where PowerShell would run Invoke-Command; uninstall leaves nothing ([#487](https://github.com/rtk-ai/icm/issues/487)) ([97f77b9](https://github.com/rtk-ai/icm/commit/97f77b93d9a1118a6ba005b3a23c8479948f03ae))

## [0.11.0](https://github.com/rtk-ai/icm/compare/icm-v0.10.65...icm-v0.11.0) (2026-10-06)


### ⚠ BREAKING CHANGES

* **consolidate:** `icm_memory_consolidate` needs `ids` to replace anything. Called with only `topic` (or `topic` and `summary`), which used to replace the whole topic, it now writes nothing and answers with the topic's memories and their ids, to be passed back in `ids`.

### Features

* **recall:** rank-fusion recall engine v2, now the default ([ce3e7d0](https://github.com/rtk-ai/icm/commit/ce3e7d0ac12716b5cbff1f6288b90ba4daf0856a))
* **summarizer:** API-key providers; consolidate only what was summarized ([f8b61f6](https://github.com/rtk-ai/icm/commit/f8b61f61658997f0583decca96e421049c75e232))
* **web:** 3D memory-relationship graph with topic clustering ([#470](https://github.com/rtk-ai/icm/issues/470)) ([046c3a7](https://github.com/rtk-ai/icm/commit/046c3a7305d3ba4105d39f5b6f9a8c2362a17f6e))


### Bug Fixes

* **consolidate:** consolidate_ids replaces only the memories that were read ([61c3f38](https://github.com/rtk-ai/icm/commit/61c3f387d5e03e3ec8cb66fd6912a7dca1abd578))
* **store:** open without the write lock and keep vectors across a model change ([3b20919](https://github.com/rtk-ai/icm/commit/3b209199092139b6b5a9166cdc804a4d4f63361d))

## [0.10.65](https://github.com/rtk-ai/icm/compare/icm-v0.10.64...icm-v0.10.65) (2026-09-08)


### Bug Fixes

* **release:** document that Cargo.lock changes need a paired crate commit ([#463](https://github.com/rtk-ai/icm/issues/463)) ([0a485c3](https://github.com/rtk-ai/icm/commit/0a485c3459c85439e1231f8e708973fa0726f4bd))

## [0.10.64](https://github.com/rtk-ai/icm/compare/icm-v0.10.63...icm-v0.10.64) (2026-09-08)


### Features

* **consolidate:** async consolidation queue for LLM-backed summarization ([#179](https://github.com/rtk-ai/icm/issues/179)) ([#444](https://github.com/rtk-ai/icm/issues/444)) ([4e370e9](https://github.com/rtk-ai/icm/commit/4e370e955494b35dd1a91bcbbccb6abdf4b6ed19))
* **embeddings:** bump fastembed 4-&gt;6, switch default model to e5-large ([60f7acd](https://github.com/rtk-ai/icm/commit/60f7acd89d90f851d3e558c4b1b8aa2f63abddf5))
* **store:** hierarchical database path resolution with per-project support ([#450](https://github.com/rtk-ai/icm/issues/450)) ([1db45d2](https://github.com/rtk-ai/icm/commit/1db45d26ebfb2b965050a91d9733a99bf2de0243))


### Bug Fixes

* **cli:** file extract-pending facts under each row's project ([#454](https://github.com/rtk-ai/icm/issues/454)) ([dfbe322](https://github.com/rtk-ai/icm/commit/dfbe32217af7a0e88196a4c68784268f257d6cd3))
* **embeddings:** pin onnxruntime 1.29.0 for the load-dynamic build ([4994731](https://github.com/rtk-ai/icm/commit/499473134e51fb6736eadce6ed6efab8d884c06d))
* **init:** document memoir commands in CLAUDE.md instruction block ([#435](https://github.com/rtk-ai/icm/issues/435)) ([cf9c265](https://github.com/rtk-ai/icm/commit/cf9c265637544dd928ba3770eca3d02d79e341a2))
* **init:** replace hand-rolled PATH lookup with the which crate ([#455](https://github.com/rtk-ai/icm/issues/455)) ([64d97ba](https://github.com/rtk-ai/icm/commit/64d97ba75d3c6a6968798043ca7503f8f0fbb5d0))
* **recall:** CLI recall starves under a topic/project/keyword filter ([5f24e03](https://github.com/rtk-ai/icm/commit/5f24e03a904fb8111ff583ac726e25cbd22d8fbd))
* **store,recall:** dedup data loss, FTS AND-&gt;OR, topic starvation, e5-large default ([71aad95](https://github.com/rtk-ai/icm/commit/71aad95dfbca63b569ffcb97d312ddf0d3fdceba))
* **store:** stop dedup merge from silently overwriting distinct memories ([95dfd5f](https://github.com/rtk-ai/icm/commit/95dfd5f3dbfa82cbc070f2d7aa1a05c8dd281e10))

## [0.10.63](https://github.com/rtk-ai/icm/compare/icm-v0.10.62...icm-v0.10.63) (2026-08-26)


### Bug Fixes

* **export:** restore fails for non-default embedding dimensions ([#440](https://github.com/rtk-ai/icm/issues/440)) ([c523ca4](https://github.com/rtk-ai/icm/commit/c523ca4c989391c8d8f2d883527f5a76a73de52a))

## [0.10.62](https://github.com/rtk-ai/icm/compare/icm-v0.10.61...icm-v0.10.62) (2026-08-26)


### Features

* **backup:** SQLite Online Backup API, auto-backup, icm export/import ([#431](https://github.com/rtk-ai/icm/issues/431)) ([7c1769e](https://github.com/rtk-ai/icm/commit/7c1769e31e751b263ada0a1494e532868bee7251))
* **init:** install OpenCode skills natively with YAML frontmatter ([#429](https://github.com/rtk-ai/icm/issues/429)) ([d1f70ae](https://github.com/rtk-ai/icm/commit/d1f70ae69442d4ce26b7f233aa8226a89b76ce05))


### Bug Fixes

* honor disabled extraction in PostToolUse hook ([#427](https://github.com/rtk-ai/icm/issues/427)) ([2623aa4](https://github.com/rtk-ai/icm/commit/2623aa44a70a6b3b3ff699fca561d32dc97b7e6f))

## [0.10.61](https://github.com/rtk-ai/icm/compare/icm-v0.10.60...icm-v0.10.61) (2026-07-28)


### Features

* **feedback:** add semantic search fallback (icm_feedback_search) ([#404](https://github.com/rtk-ai/icm/issues/404)) ([ca5af46](https://github.com/rtk-ai/icm/commit/ca5af46a64c3e10834278b53f75b59fc3f2dcdf2))


### Bug Fixes

* **consolidate:** attach embeddings to the merged memory, CLI + MCP ([#400](https://github.com/rtk-ai/icm/issues/400)) ([dc8fc4b](https://github.com/rtk-ai/icm/commit/dc8fc4b41c648bc9c38b4b2bea46fd18dc002307))
* **http-api:** attach an embedding to /consolidate's merged memory ([#402](https://github.com/rtk-ai/icm/issues/402)) ([bd9de1a](https://github.com/rtk-ai/icm/commit/bd9de1a4fc509554e086a19be06113c1a9e7cd5f))
* **tui:** attach an embedding to the consolidate action's merged memory ([#403](https://github.com/rtk-ai/icm/issues/403)) ([cc4f46d](https://github.com/rtk-ai/icm/commit/cc4f46d96426b947bd40cbe3fa839603fa8fef04))

## [0.10.60](https://github.com/rtk-ai/icm/compare/icm-v0.10.59...icm-v0.10.60) (2026-07-27)


### Features

* **embeddings:** Windows onnxruntime download + dll pre-flight ([#345](https://github.com/rtk-ai/icm/issues/345)) ([#351](https://github.com/rtk-ai/icm/issues/351)) ([f9d3745](https://github.com/rtk-ai/icm/commit/f9d37456625036ca7e321b540924fa675da98a3f))


### Bug Fixes

* **cli:** compare versions numerically and report rollback failures accurately in icm upgrade ([#386](https://github.com/rtk-ai/icm/issues/386)) ([c1003a3](https://github.com/rtk-ai/icm/commit/c1003a3d3fc8b63a1f80b591ac5d3d3d4ab3e443))
* **cli:** flatten embedded newlines in list/recall/briefing output ([#379](https://github.com/rtk-ai/icm/issues/379)) ([087441d](https://github.com/rtk-ai/icm/commit/087441db1fc5803bbe504f91f99e9bd3496a3ac1))
* **cli:** harden upgrade binary write and import directory walk ([#377](https://github.com/rtk-ai/icm/issues/377)) ([10f7ef8](https://github.com/rtk-ai/icm/commit/10f7ef8b1d04372d4e32b47b24b6645b12db3126))
* **cli:** warn when an explicitly-set ICM_CONFIG path does not exist ([#388](https://github.com/rtk-ai/icm/issues/388)) ([1018123](https://github.com/rtk-ai/icm/commit/10181237244d7de44f8e5b4118aa451c22babb01))
* **cli:** write config/backup/manifest files atomically ([#381](https://github.com/rtk-ai/icm/issues/381)) ([0e4947b](https://github.com/rtk-ai/icm/commit/0e4947bbb84ddee412d4f8b2cf2366b4b27484e9))
* **cloud:** percent-encode the `since` query parameter ([#382](https://github.com/rtk-ai/icm/issues/382)) ([fd96e72](https://github.com/rtk-ai/icm/commit/fd96e72ab324f124db5f787a68bc744f8388c26d))
* **cloud:** stop pull from destroying local data, close OAuth CSRF + TOCTOU + cleartext gaps ([#362](https://github.com/rtk-ai/icm/issues/362)) ([4c34d13](https://github.com/rtk-ai/icm/commit/4c34d139ce0e9b67ce13e771aff00996ab73ee3b))
* **embeddings:** don't follow a pre-existing symlink when writing the downloaded onnxruntime library ([#389](https://github.com/rtk-ai/icm/issues/389)) ([7282272](https://github.com/rtk-ai/icm/commit/72822726fad643457dc98ea322c7bf32315a8eba))
* **extract-pending:** fall back to fastembed on LLM runtime failure too ([#395](https://github.com/rtk-ai/icm/issues/395)) ([3bd8faa](https://github.com/rtk-ai/icm/commit/3bd8faa84ea266c16b3808b3907d59edcbb5a3e1))
* **extract:** attach the embedder's vector to extracted facts ([#394](https://github.com/rtk-ai/icm/issues/394)) ([625d630](https://github.com/rtk-ai/icm/commit/625d630747862530ab457ca71842c959b2c8cc94))
* **extract:** bound entity/fact extraction cost, fix classify_fact substring matches ([#383](https://github.com/rtk-ai/icm/issues/383)) ([81ff9b1](https://github.com/rtk-ai/icm/commit/81ff9b17f4de248ae2697e02cd4199c30c9f8bd4))
* **extract:** flatten embedded newlines in recall_context, fix false trust-boundary claim ([#361](https://github.com/rtk-ai/icm/issues/361)) ([58724d0](https://github.com/rtk-ai/icm/commit/58724d079488653b4dda5661b27b2388e329dacc))
* **extract:** harden the semantic scorer against dimension mismatch and non-finite similarity ([#385](https://github.com/rtk-ai/icm/issues/385)) ([d96c93a](https://github.com/rtk-ai/icm/commit/d96c93a230177ec71f3a941d8fec5a4cdc39ca86))
* **extract:** word-boundary keyword matching, cap consolidation prompt input, strip embedding from JSON recall ([#367](https://github.com/rtk-ai/icm/issues/367)) ([352d069](https://github.com/rtk-ai/icm/commit/352d069e22a4b271ef64718a5ccc0d15a263236b))
* **hooks:** cap inline extraction input size ([#380](https://github.com/rtk-ai/icm/issues/380)) ([e850646](https://github.com/rtk-ai/icm/commit/e850646bbb8184454d97ffae82bbed9f0eafd290))
* **http-api:** recover from a poisoned store mutex instead of dying permanently ([#374](https://github.com/rtk-ai/icm/issues/374)) ([dd57873](https://github.com/rtk-ai/icm/commit/dd578730556e0303b89a8af2361d0a63c8973060))
* **http:** refuse non-loopback bind without a token, constant-time auth compares ([#360](https://github.com/rtk-ai/icm/issues/360)) ([9087a53](https://github.com/rtk-ai/icm/commit/9087a53d2096e9a9f2c563fe2ca15a2acf0d6b51))
* **import:** use the semantic multilingual scorer when an embedder is available ([#391](https://github.com/rtk-ai/icm/issues/391)) ([283c37b](https://github.com/rtk-ai/icm/commit/283c37b8d2df1bc5f336440cbe332ab5123ae2f2))
* **learn:** dedupe dependency names, block workspace-member path traversal ([#369](https://github.com/rtk-ai/icm/issues/369)) ([dfbbe98](https://github.com/rtk-ai/icm/commit/dfbbe98fc69592fc8dd47bf6920e7e383850f256))
* **mcp:** keep stdout protocol-pure, cap stdin during read, share project detection ([#355](https://github.com/rtk-ai/icm/issues/355)) ([69ef05b](https://github.com/rtk-ai/icm/commit/69ef05bffb4ac5d127c3bbbc5c142d3832c3b562))
* **memoir:** escape LIKE wildcards, cap refine definition, escape DOT export ([#370](https://github.com/rtk-ai/icm/issues/370)) ([4bbe55c](https://github.com/rtk-ai/icm/commit/4bbe55cc2b2d5df2c11d29bd4874899e6d0ad06e))
* **recall:** un-invert BM25 scoring, fix dedup + importance downgrade, fix MCP filter-after-limit ([#363](https://github.com/rtk-ai/icm/issues/363)) ([833a8d8](https://github.com/rtk-ai/icm/commit/833a8d862c2925a5aa0073de8b4c17c174991580))
* **store:** clean up dangling related_ids on consolidate too, all 3 backends ([#393](https://github.com/rtk-ai/icm/issues/393)) ([f90ea45](https://github.com/rtk-ai/icm/commit/f90ea453d68198d32463ede043daf006b03d4e79))
* **summarizer:** fix subprocess pipe-deadlock in CLI-shelling providers ([#375](https://github.com/rtk-ai/icm/issues/375)) ([51b6ac4](https://github.com/rtk-ai/icm/commit/51b6ac4a36a133044913775d3e8018b582b5e31d))
* **tui:** clamp overlay rects to the frame, restore terminal on panic and early error ([#364](https://github.com/rtk-ai/icm/issues/364)) ([35ceb10](https://github.com/rtk-ai/icm/commit/35ceb10122cafd5e9cfda2ea14a73f6234d7d481))
* **tui:** stop showing stale/wrong data after actions and navigation ([#373](https://github.com/rtk-ai/icm/issues/373)) ([2f84687](https://github.com/rtk-ai/icm/commit/2f84687ec5e978ee3c60e83f2526c49e42763ea4))
* **uninstall:** don't silently skip the --purge-data safety check ([#378](https://github.com/rtk-ai/icm/issues/378)) ([36064ff](https://github.com/rtk-ai/icm/commit/36064ff47b77cd72f41a017e7c666009f2c51940))
* **uninstall:** flag ambiguous markdown blocks instead of guessing, use hardened hook matcher ([#366](https://github.com/rtk-ai/icm/issues/366)) ([992040c](https://github.com/rtk-ai/icm/commit/992040c05866e1365d6a79085a0d551f779a33cc))
* **web:** block CSRF on decay/prune/consolidate, fix credentials TOCTOU ([#372](https://github.com/rtk-ai/icm/issues/372)) ([17f7aa9](https://github.com/rtk-ai/icm/commit/17f7aa9c0acfd20a50630b0b658fce77712b99fc))
* **web:** recover from a poisoned store mutex instead of cascading panics ([#357](https://github.com/rtk-ai/icm/issues/357)) ([8f913a9](https://github.com/rtk-ai/icm/commit/8f913a9a01d2718146cc61b2086b9b74df250b38))

## [0.10.59](https://github.com/rtk-ai/icm/compare/icm-v0.10.58...icm-v0.10.59) (2026-07-25)


### Features

* **embeddings:** add load-dynamic ort variant for homebrew-core builds ([#345](https://github.com/rtk-ai/icm/issues/345)) ([#346](https://github.com/rtk-ai/icm/issues/346)) ([fe2fdcb](https://github.com/rtk-ai/icm/commit/fe2fdcbf4c8c77e742d8d5ae7786e698aeb4288c))
* **embeddings:** first-launch opt-in onnxruntime download for load-dynamic build ([#345](https://github.com/rtk-ai/icm/issues/345)) ([#348](https://github.com/rtk-ai/icm/issues/348)) ([2b1d6e7](https://github.com/rtk-ai/icm/commit/2b1d6e7e387636cc6c6c5af93d5063e2cd563e96))

## [0.10.58](https://github.com/rtk-ai/icm/compare/icm-v0.10.57...icm-v0.10.58) (2026-07-24)


### Features

* **consolidate:** add `icm consolidate-all` for batch/cron rollups ([#179](https://github.com/rtk-ai/icm/issues/179)) ([b9b4d21](https://github.com/rtk-ai/icm/commit/b9b4d212a3e5ec55579d33c827c1d26c5297ce66))
* **consolidate:** add `icm consolidate-all` for batch/cron rollups ([#179](https://github.com/rtk-ai/icm/issues/179)) ([6d7858c](https://github.com/rtk-ai/icm/commit/6d7858c021c3ab411905841b2495ca49a890cb49))
* **hooks:** add `icm hook disable` ([#268](https://github.com/rtk-ai/icm/issues/268)) ([9c8c802](https://github.com/rtk-ai/icm/commit/9c8c80228f614fa0656b8e2b16e7770dd5cffa38))
* **hooks:** add `icm hook disable` to remove ICM hooks ([#268](https://github.com/rtk-ai/icm/issues/268)) ([1c0c35f](https://github.com/rtk-ai/icm/commit/1c0c35f8209b97ea04f70a21597a16576aae9960))
* **hooks:** note reformatting/comment-drop in hook disable output ([098d54a](https://github.com/rtk-ai/icm/commit/098d54a1ff85d79f2a538f702a535137c7956e1f))
* **store:** `icm repair` + database integrity in `icm doctor` ([#313](https://github.com/rtk-ai/icm/issues/313)) ([48a1512](https://github.com/rtk-ai/icm/commit/48a15126ff9291e0d12cf7bd4c5a1817cf41d289))
* **store:** icm repair + database integrity in icm doctor ([#313](https://github.com/rtk-ai/icm/issues/313)) ([ab80b04](https://github.com/rtk-ai/icm/commit/ab80b04d476a91c68290477cfec8baf23385543a))
* **wake-up:** LLM-summarized briefing, cached + loaded at session start ([#165](https://github.com/rtk-ai/icm/issues/165)) ([f48fd7e](https://github.com/rtk-ai/icm/commit/f48fd7e3f81daf82c08911e31b2905f8087a78fc))
* **wake-up:** LLM-summarized briefing, cached and loaded at session start ([#165](https://github.com/rtk-ai/icm/issues/165)) ([ba17fcb](https://github.com/rtk-ai/icm/commit/ba17fcb84b4c126614b798e2be13111e45e8422b))


### Bug Fixes

* **consolidate:** guard consolidate-all against lexical-by-default and threshold 0 ([67dd838](https://github.com/rtk-ai/icm/commit/67dd838db5d559a8f17e954ad86c0ad4fbdb0b17))
* **hooks:** harden ICM-hook detection + cap hook stdin (security review) ([c5e43b2](https://github.com/rtk-ai/icm/commit/c5e43b23699bb232174eb40a379501360b261fc2))
* **hooks:** harden ICM-hook detection + cap hook stdin (security review) ([e551c27](https://github.com/rtk-ai/icm/commit/e551c27814df67a74dd3520357faa1367b6160ee))
* **hooks:** stop SessionEnd from spawning a self-sustaining claude -p loop ([#322](https://github.com/rtk-ai/icm/issues/322)) ([b2bb71d](https://github.com/rtk-ai/icm/commit/b2bb71d4a36786677f451aed3c1f2ab0e61b1a61))
* **hooks:** stop SessionEnd self-sustaining `claude -p` spawn loop ([#322](https://github.com/rtk-ai/icm/issues/322)) ([e24961f](https://github.com/rtk-ai/icm/commit/e24961f323d9b8ec94cddb8cbacda3a6c5eded72))
* **mcp:** honor auto_consolidate config on MCP store path ([#318](https://github.com/rtk-ai/icm/issues/318)) ([fea20f9](https://github.com/rtk-ai/icm/commit/fea20f91e3ac1cffb19eb742b98a1ebf44f3e8d2))
* **mcp:** honor auto_consolidate config on the MCP store path ([#318](https://github.com/rtk-ai/icm/issues/318)) ([1accc36](https://github.com/rtk-ai/icm/commit/1accc36675d68ce28c33e4c409e528600408a640))
* **recall:** keyword-OR fallback when FTS AND-match misses natural-language queries ([bd3a0f1](https://github.com/rtk-ai/icm/commit/bd3a0f187cb5020f6ea57a58fca2b3e309796226))
* **recall:** keyword-OR fallback when FTS AND-match misses natural-language queries ([c54ffbe](https://github.com/rtk-ai/icm/commit/c54ffbe14a30a6591a25e738db978c33e5713add))
* **recall:** rank keyword-fallback candidates by relevance, add cross-project coverage ([b934509](https://github.com/rtk-ai/icm/commit/b934509c9a8081c3a37ac3389eeb2227de3182ca))
* **store:** detect FTS index/content desync (rank=1) + backup robustness ([#313](https://github.com/rtk-ai/icm/issues/313)) ([d16f3c1](https://github.com/rtk-ai/icm/commit/d16f3c171c0e3e44c1cfacdd211ee2c98edda8df))
* **store:** make `icm doctor` and `repair --dry-run` truly read-only ([#313](https://github.com/rtk-ai/icm/issues/313)) ([af2cbc3](https://github.com/rtk-ai/icm/commit/af2cbc34938515bbd54e123d1065bd84e194302f))
* **store:** make icm doctor and repair --dry-run truly read-only ([#313](https://github.com/rtk-ai/icm/issues/313)) ([bdc955a](https://github.com/rtk-ai/icm/commit/bdc955a0cefe1cf7e5354d70ca78238b3524abda))
* **wake-up:** don't let a stale briefing cache mask an empty store ([#165](https://github.com/rtk-ai/icm/issues/165)) ([8bf702c](https://github.com/rtk-ai/icm/commit/8bf702c6f996e86356728e753c654a1d5199683e))

## [0.10.57](https://github.com/rtk-ai/icm/compare/icm-v0.10.56...icm-v0.10.57) (2026-06-24)


### Features

* **store:** runtime backend selection via ICM_DB_BACKEND ([#301](https://github.com/rtk-ai/icm/issues/301)) ([ae6c205](https://github.com/rtk-ai/icm/commit/ae6c20599be49f868d4c0f183d7758890c645d1f))
* **store:** select storage backend at runtime via ICM_DB_BACKEND ([#301](https://github.com/rtk-ai/icm/issues/301)) ([13a3fbd](https://github.com/rtk-ai/icm/commit/13a3fbd31d8b71a97be1f6a214c47cfd0e78a6bd))

## [0.10.56](https://github.com/rtk-ai/icm/compare/icm-v0.10.55...icm-v0.10.56) (2026-06-23)


### Features

* **store:** add opt-in pluggable OpenSearch backend ([#301](https://github.com/rtk-ai/icm/issues/301)) ([0f03cab](https://github.com/rtk-ai/icm/commit/0f03cab8a830fc9fd2ed84d01b03e2b94e1c1bc0))
* **store:** opt-in pluggable OpenSearch backend ([#301](https://github.com/rtk-ai/icm/issues/301)) ([9722daa](https://github.com/rtk-ai/icm/commit/9722daaf1ad8b2d5f47292660f27855608884f9e))

## [0.10.55](https://github.com/rtk-ai/icm/compare/icm-v0.10.54...icm-v0.10.55) (2026-06-23)


### Features

* **store:** add opt-in pluggable PostgreSQL backend ([#301](https://github.com/rtk-ai/icm/issues/301)) ([9d3426b](https://github.com/rtk-ai/icm/commit/9d3426bdb8cb7855728e92341294bff537645c62))
* **store:** opt-in pluggable PostgreSQL backend ([#301](https://github.com/rtk-ai/icm/issues/301)) ([f5325b5](https://github.com/rtk-ai/icm/commit/f5325b5d0dff3c074a9b8697aca952e57eea4b3c))


### Bug Fixes

* **cli:** compile the postgres backend without the embeddings feature ([6f7dff1](https://github.com/rtk-ai/icm/commit/6f7dff15979b1cda50bddcf46e40b9862f9d5847))

## [0.10.54](https://github.com/rtk-ai/icm/compare/icm-v0.10.53...icm-v0.10.54) (2026-06-21)


### Features

* **init:** Add `icm forget` and `icm list` to `icm_block` ([#252](https://github.com/rtk-ai/icm/issues/252)) ([b698ee6](https://github.com/rtk-ai/icm/commit/b698ee6517c17fae51d2c88902bfe22596ac3958))


### Bug Fixes

* **project:** resolve worktree directory name as main repo project ([#235](https://github.com/rtk-ai/icm/issues/235)) ([01e0c91](https://github.com/rtk-ai/icm/commit/01e0c91ca23d94434f615944603c23f31eb2a740))

## [0.10.53](https://github.com/rtk-ai/icm/compare/icm-v0.10.52...icm-v0.10.53) (2026-06-21)


### Features

* **serve:** persistent local HTTP API with warm model + TOON-first responses (closes [#290](https://github.com/rtk-ai/icm/issues/290)) ([#291](https://github.com/rtk-ai/icm/issues/291)) ([fd8acd6](https://github.com/rtk-ai/icm/commit/fd8acd60dfa5a166be65c4822ec0719976d80e1f))


### Bug Fixes

* **init:** Codex PostToolUse is opt-in to avoid 14k-event-per-day noise (closes [#288](https://github.com/rtk-ai/icm/issues/288)) ([#293](https://github.com/rtk-ai/icm/issues/293)) ([7224cdf](https://github.com/rtk-ai/icm/commit/7224cdf61419e261ba6b8a518f8f8ef228af2832))

## [0.10.52](https://github.com/rtk-ai/icm/compare/icm-v0.10.51...icm-v0.10.52) (2026-06-14)


### Features

* **facts:** structured (entity, key, value) layer with supersession (closes [#273](https://github.com/rtk-ai/icm/issues/273)) ([#279](https://github.com/rtk-ai/icm/issues/279)) ([cc43fb5](https://github.com/rtk-ai/icm/commit/cc43fb58e60f11042cca8a6d11b1b8efaa2e42f1))
* **hook:** always-on bounded context snapshot (closes [#271](https://github.com/rtk-ai/icm/issues/271)) ([#277](https://github.com/rtk-ai/icm/issues/277)) ([7fe90b1](https://github.com/rtk-ai/icm/commit/7fe90b14000bdad5d9c6898478fa3f0b5b917899))
* **hook:** auto-archive sessions + icm sessions command (closes [#272](https://github.com/rtk-ai/icm/issues/272)) ([#278](https://github.com/rtk-ai/icm/issues/278)) ([1268476](https://github.com/rtk-ai/icm/commit/1268476c7a9c34cf8f9e6621d667c923251267b0))
* **hook:** auto-capture code areas the agent edits (closes [#196](https://github.com/rtk-ai/icm/issues/196)) ([#261](https://github.com/rtk-ai/icm/issues/261)) ([2ed9547](https://github.com/rtk-ai/icm/commit/2ed954787737c35a0c1905f1f223bb793d536dfc))
* **init:** add `/remember-session` skill for session checkpointing ([#251](https://github.com/rtk-ai/icm/issues/251)) ([d2edca3](https://github.com/rtk-ai/icm/commit/d2edca3488e45671f42202243025b09af6e1512f))
* **init:** support Pi (pi.dev) harness out of the box ([#265](https://github.com/rtk-ai/icm/issues/265)) ([e2e4079](https://github.com/rtk-ai/icm/commit/e2e4079b52f3dcf5af6a16ec1d1d9d084603b43e))
* **store:** --read-only mode for read-like commands in sandboxed environments (closes [#263](https://github.com/rtk-ai/icm/issues/263)) ([#282](https://github.com/rtk-ai/icm/issues/282)) ([4c73f40](https://github.com/rtk-ai/icm/commit/4c73f40332d0120999a6af08e653fa84546445f4))


### Bug Fixes

* **config:** display auto_consolidate_enabled and auto_consolidate_threshold ([#264](https://github.com/rtk-ai/icm/issues/264)) ([6f33604](https://github.com/rtk-ai/icm/commit/6f3360412ec0748e75ec89a441506f0a5bfee7cc))
* **display:** render recall --format detail and tui timestamps in local timezone (closes [#254](https://github.com/rtk-ai/icm/issues/254)) ([#283](https://github.com/rtk-ai/icm/issues/283)) ([8c00775](https://github.com/rtk-ai/icm/commit/8c0077529daf86bc54af75e058d1fa3fceed7eca))
* **embeddings:** apply e5 query/passage instruction prefixes ([#260](https://github.com/rtk-ai/icm/issues/260)) ([1903915](https://github.com/rtk-ai/icm/commit/1903915f0be3aab3f70a006963815ec5664e27b6))
* **init:** /recall skill uses icm wake-up when called with no args ([#250](https://github.com/rtk-ai/icm/issues/250)) ([842b5d1](https://github.com/rtk-ai/icm/commit/842b5d1615bc8970a157d3a546c390720567b1ca))
* **store:** preserve stored embedding dims when no embedder is loaded (closes [#267](https://github.com/rtk-ai/icm/issues/267)) ([#281](https://github.com/rtk-ai/icm/issues/281)) ([fbbc423](https://github.com/rtk-ai/icm/commit/fbbc4239d99cda6b440052fe05c3f27dcd2ba6cf))
* **summarizer:** suppress thinking-mode reasoning on Ollama + clearer empty errors (closes [#253](https://github.com/rtk-ai/icm/issues/253)) ([#284](https://github.com/rtk-ai/icm/issues/284)) ([ae13e8e](https://github.com/rtk-ai/icm/commit/ae13e8e89f88b0b5d86cd3268c7000afaefd8818))

## [0.10.51](https://github.com/rtk-ai/icm/compare/icm-v0.10.50...icm-v0.10.51) (2026-06-13)


### Features

* **cli:** add `remember` subcommand ([1f31222](https://github.com/rtk-ai/icm/commit/1f31222ab1bdf34ed1c71d9f056dccd489032697))
* **list:** add --format human|toon|json|toml and --limit (closes [#269](https://github.com/rtk-ai/icm/issues/269)) ([9f054a2](https://github.com/rtk-ai/icm/commit/9f054a2c290f1cc7ae06fbd477342bbd052cbfb6))
* **list:** add --format json|toon|toml and --limit (closes [#269](https://github.com/rtk-ai/icm/issues/269)) ([818cfa2](https://github.com/rtk-ai/icm/commit/818cfa240e247bc374c91312b6fe2e4edb9d3465))


### Bug Fixes

* **cli:** char-align all truncation slices to prevent multibyte panic ([81f5056](https://github.com/rtk-ai/icm/commit/81f5056422761509c9568238c0ed376da7f21c7c))
* **cli:** char-align all truncation slices to prevent multibyte panic ([7e8b34e](https://github.com/rtk-ai/icm/commit/7e8b34e98b9216cac41000f28f53b62601f1adaa))
* **cli:** remove audit note from --db help text ([5a945dc](https://github.com/rtk-ai/icm/commit/5a945dc5c79c107f6e5c34d7d774d3bb7f7a3e02))
* **codex:** drop unsupported updatedInput + generalize instruction template ([3189398](https://github.com/rtk-ai/icm/commit/31893980b6704b475742fe6157d83eaf407fc70a))
* **hook:** drop unsupported updatedInput from PreToolUse response ([d6fc2eb](https://github.com/rtk-ai/icm/commit/d6fc2eb5849ffeecddc4fad3d75c849a2197e6b9)), closes [#237](https://github.com/rtk-ai/icm/issues/237)
* **install:** make the icm instruction block file-agnostic ([4f8f397](https://github.com/rtk-ai/icm/commit/4f8f397e26c276890f7f1a6701f262915b9d0c1f)), closes [#238](https://github.com/rtk-ai/icm/issues/238)

## [0.10.50](https://github.com/rtk-ai/icm/compare/icm-v0.10.49...icm-v0.10.50) (2026-05-23)


### Features

* **init:** default cli mode writes to global per-tool paths; --per-project for cwd ([20666db](https://github.com/rtk-ai/icm/commit/20666db02c9c7ecf5c3d39436d6f50600c6d576b))
* **init:** gate every mode by detect_tool and record the install manifest ([55233a7](https://github.com/rtk-ai/icm/commit/55233a7e85dc95d8e346d17e7515b13a21eddd90))
* **init:** scaffold install manifest module ([1073e48](https://github.com/rtk-ai/icm/commit/1073e48ad01e1d7b98c5842f67119b8721737fa1))
* **uninstall:** --scan-dir, process detection, --purge-data guard ([ebf1b67](https://github.com/rtk-ai/icm/commit/ebf1b6781e2e7c1776b2fbfda971ec41ec83dc82))
* **uninstall:** catalog every location cmd_init may have touched ([c9cee09](https://github.com/rtk-ai/icm/commit/c9cee09d421d3cb985eac8be3002dab5c3f43dde))
* **uninstall:** discovery + --check / --dry-run / --audit modes ([48b4207](https://github.com/rtk-ai/icm/commit/48b4207945868d24b764f74917de9bcf44b75bfd))
* **uninstall:** first-class `icm uninstall` with backups, dry-run, audit, check ([2b7b6a2](https://github.com/rtk-ai/icm/commit/2b7b6a2905e6b5da7526edccb9f8ebc73f3e8f09))
* **uninstall:** integration tests, audit-mode purge wording, dead-code cleanup ([62b040d](https://github.com/rtk-ai/icm/commit/62b040d7e86acab759091eaa8ff609757b16ccbc))
* **uninstall:** scaffold uninstall subcommand and clap surface ([e259fb9](https://github.com/rtk-ai/icm/commit/e259fb993f778a59918dfd91db0ff2c8d00c6e62))
* **uninstall:** strippers, timestamped backups, mutation phase ([72b71a7](https://github.com/rtk-ai/icm/commit/72b71a7cc2bf2718f0ab06833044c8c7b94f25af))


### Bug Fixes

* **extraction:** default summarizer to auto, fall back to fastembed ([cd6f24d](https://github.com/rtk-ai/icm/commit/cd6f24dbbb52e7a13d06d01e2539b26a04b811d4))
* **extraction:** defer fastembed extraction off the per-tool-call hot path ([ebeda6d](https://github.com/rtk-ai/icm/commit/ebeda6dca6999ae13c7fc61e52c97885a5fdce1c))
* **extraction:** defer fastembed extraction off the per-tool-call hot path ([f82c25f](https://github.com/rtk-ai/icm/commit/f82c25f3efe25e47f349403df9897445debc66ba)), closes [#239](https://github.com/rtk-ai/icm/issues/239)
* **init:** create parent dir before writing settings.json hooks ([4b2e5e4](https://github.com/rtk-ai/icm/commit/4b2e5e4337e59c9501a369f30b41892c855b07c6))
* **init:** gate by detect_tool, install manifest, global paths by default ([004c8cd](https://github.com/rtk-ai/icm/commit/004c8cd163ed26ee1375ff502e1150db3237675d))
* **uninstall:** cross-platform tests (Windows path separators, macOS data dirs) ([0a476b0](https://github.com/rtk-ai/icm/commit/0a476b0b02c6532533ced83865ff9d9101949487))
* **uninstall:** default backup path under data_dir, scope process detection, README polish ([cff4abf](https://github.com/rtk-ai/icm/commit/cff4abfb2fbbc8393e3b9b2f6f38d4eaab6defae))
* **uninstall:** refuse to mutate symlinks (target would be modified without backup) ([e415faf](https://github.com/rtk-ai/icm/commit/e415fafee9f8fb8a2569f97c3402c04771102cd8))
* **uninstall:** use unwrap_or instead of unwrap_or_else in backup test ([f2a261a](https://github.com/rtk-ai/icm/commit/f2a261a0c2b74f48372e679629eb3cc089121991))

## [0.10.49](https://github.com/rtk-ai/icm/compare/icm-v0.10.48...icm-v0.10.49) (2026-05-11)


### Features

* **hooks:** structured telemetry table + `icm hook-log` / `icm hook-stats` ([#222](https://github.com/rtk-ai/icm/issues/222)) ([a923286](https://github.com/rtk-ai/icm/commit/a92328635dc46926abbb52ec6962164ba9fae4ea))

## [0.10.48](https://github.com/rtk-ai/icm/compare/icm-v0.10.47...icm-v0.10.48) (2026-05-10)


### Features

* **extract:** async LLM-CLI extraction path (50ms hooks via pending queue) ([#219](https://github.com/rtk-ai/icm/issues/219)) ([9774aba](https://github.com/rtk-ai/icm/commit/9774aba11d05e34e250bf93714e3c1a6772bceb5))

## [0.10.47](https://github.com/rtk-ai/icm/compare/icm-v0.10.46...icm-v0.10.47) (2026-05-10)


### Bug Fixes

* **hook:** extract output from per-tool tool_response shapes (Bash/Read/Write) ([#216](https://github.com/rtk-ai/icm/issues/216)) ([fa8a20c](https://github.com/rtk-ai/icm/commit/fa8a20cac30a2b8f5f2876c8367a8d42fd3bed2a))

## [0.10.46](https://github.com/rtk-ai/icm/compare/icm-v0.10.45...icm-v0.10.46) (2026-05-10)


### Bug Fixes

* **hook:** read Claude Code 2.x tool_response.output payload (CRITICAL) ([#212](https://github.com/rtk-ai/icm/issues/212)) ([9bc2009](https://github.com/rtk-ai/icm/commit/9bc20090fec5c7aa5e5eb5d316d56008b4e713b1))
* **init:** turn 7 init unwrap panics into proper error returns ([#213](https://github.com/rtk-ai/icm/issues/213)) ([647f1b3](https://github.com/rtk-ai/icm/commit/647f1b32bc8e2a9b3dae569e7113b996371509dd))

## [0.10.45](https://github.com/rtk-ai/icm/compare/icm-v0.10.44...icm-v0.10.45) (2026-05-10)


### Bug Fixes

* **consolidate, health:** warn that provider=none is a lexical join, not a summary ([#203](https://github.com/rtk-ai/icm/issues/203)) ([f0bbdef](https://github.com/rtk-ai/icm/commit/f0bbdefbc8ac8baaa3044fdbdf4fa975ade946b9))
* **display:** respect TZ env on every CLI/MCP timestamp render ([#205](https://github.com/rtk-ai/icm/issues/205)) ([6deca6f](https://github.com/rtk-ai/icm/commit/6deca6f85984430219ab594fa054da2e4d3686f8))
* **doctor:** walk every platform icm init configures, not just Gemini ([#204](https://github.com/rtk-ai/icm/issues/204)) ([ba739e0](https://github.com/rtk-ai/icm/commit/ba739e00bdddfb83588a93f756b3b8da9e1d51aa))
* **hook:** emit Cursor-shaped JSON when invoked from Cursor ([#209](https://github.com/rtk-ai/icm/issues/209)) ([b57965d](https://github.com/rtk-ai/icm/commit/b57965d0e774c2b66d22d6e3387e891d58e5a566))
* **import:** truncate at UTF-8 char boundary to avoid panic on multibyte chars ([#201](https://github.com/rtk-ai/icm/issues/201)) ([12b3606](https://github.com/rtk-ai/icm/commit/12b360612196e3faeed4e30e1b4b4c1ca2ecff92))
* **init, doctor:** forward-slash bin path on Windows + match icm.exe in detect ([#206](https://github.com/rtk-ai/icm/issues/206)) ([c2fd039](https://github.com/rtk-ai/icm/commit/c2fd0393079de59507bfc44dd8771c74bf351460))
* **tui:** drop crossterm key Release events on Windows to stop double-fire ([#208](https://github.com/rtk-ai/icm/issues/208)) ([2a782c7](https://github.com/rtk-ai/icm/commit/2a782c74c867865302bd8f792ede6e44ff6d19ab))

## [0.10.44](https://github.com/rtk-ai/icm/compare/icm-v0.10.43...icm-v0.10.44) (2026-05-05)


### Features

* **consolidate:** pluggable LLM summarizer (TOML/CLI/TUI, claude/codex/gemini/ollama) ([#178](https://github.com/rtk-ai/icm/issues/178)) ([d58026a](https://github.com/rtk-ai/icm/commit/d58026a5c833bbfc41e13b3163664768aafd5861))
* **extract:** multilingual semantic scoring via embedder anchors ([#183](https://github.com/rtk-ai/icm/issues/183)) ([71339fb](https://github.com/rtk-ai/icm/commit/71339fbd825b639502323a08de6bd397b4a63450))


### Bug Fixes

* **cli, recall:** paraphrase dedup + reject duplicate --db flag ([#195](https://github.com/rtk-ai/icm/issues/195)) ([27d1c21](https://github.com/rtk-ai/icm/commit/27d1c2139f899475c2cb522857282262132ad9c4))
* **cli:** contract violations on recall --format and decay --factor ([#189](https://github.com/rtk-ai/icm/issues/189)) ([5a569bb](https://github.com/rtk-ai/icm/commit/5a569bb85449a30e2d17f695769117a5678c9d19))
* **cli:** forget rejects id+topic combo and empty topic ([#193](https://github.com/rtk-ai/icm/issues/193)) ([2102729](https://github.com/rtk-ai/icm/commit/21027291f95a11e70bb39a051c5b635a00de8188))
* **extract:** drop mid-sentence fragments from auto-extraction ([#182](https://github.com/rtk-ai/icm/issues/182)) ([38b6566](https://github.com/rtk-ai/icm/commit/38b656667aa0c63dd7fca1b9533c649e79a964ee))
* **extract:** refine anchors for CJK + Constraint + Architecture + Preference ([#194](https://github.com/rtk-ai/icm/issues/194)) ([165b737](https://github.com/rtk-ai/icm/commit/165b737376ddf89628f0e3e9caafbacf4437e912))
* **hooks:** swallow non-UTF8 stdin + bump busy_timeout to 30s ([#192](https://github.com/rtk-ai/icm/issues/192)) ([dc5f6f9](https://github.com/rtk-ai/icm/commit/dc5f6f9184999d83dbdc5b9627f21ee5a8beefe5))
* **recall:** cross-project knowledge fallback + drop noise on off-topic queries ([#188](https://github.com/rtk-ai/icm/issues/188)) ([db39af7](https://github.com/rtk-ai/icm/commit/db39af7a3df8536bce0098529b3b2d1274008c24))
* **safety:** input validation + transcript read cap ([#187](https://github.com/rtk-ai/icm/issues/187)) ([d04a24a](https://github.com/rtk-ai/icm/commit/d04a24abe85ef92e77924cca358306847e979714))
* **security:** reject shell substitution + redirection in PreToolUse auto-allow ([#184](https://github.com/rtk-ai/icm/issues/184)) ([c919045](https://github.com/rtk-ai/icm/commit/c9190454478a4d16434f0bc6dd53f5176d7ccf97))

## [0.10.43](https://github.com/rtk-ai/icm/compare/icm-v0.10.42...icm-v0.10.43) (2026-05-02)


### Features

* **cli:** add `icm bench-format` to compare recall payload token costs ([#166](https://github.com/rtk-ai/icm/issues/166)) ([9d44fa8](https://github.com/rtk-ai/icm/commit/9d44fa8dfa1e6b00124776904b01d6dbfa899847))
* **recall:** TOON default + LRU cache + batched neighbour fetch ([#167](https://github.com/rtk-ai/icm/issues/167)) ([6bd2ca4](https://github.com/rtk-ai/icm/commit/6bd2ca4fe1e4847ab6e011133c726af710e344ee))

## [0.10.42](https://github.com/rtk-ai/icm/compare/icm-v0.10.41...icm-v0.10.42) (2026-04-30)


### Bug Fixes

* **audit-batch-13:** chronological transcript assembly + filter post-expand ([#163](https://github.com/rtk-ai/icm/issues/163)) ([cc74a5c](https://github.com/rtk-ai/icm/commit/cc74a5c44603ec11a23191eea1b863b78b0687ca))

## [0.10.41](https://github.com/rtk-ai/icm/compare/icm-v0.10.40...icm-v0.10.41) (2026-04-30)


### Bug Fixes

* **audit-batch-12:** prune dry-run alignment + transcript code-fence + recall --project ([#161](https://github.com/rtk-ai/icm/issues/161)) ([8918304](https://github.com/rtk-ai/icm/commit/8918304613799f095b9a89f73f77f3749b94d4c8))

## [0.10.40](https://github.com/rtk-ai/icm/compare/icm-v0.10.39...icm-v0.10.40) (2026-04-30)


### Features

* **init:** default to CLI-only integration (no MCP) ([#158](https://github.com/rtk-ai/icm/issues/158)) ([fcfbb73](https://github.com/rtk-ai/icm/commit/fcfbb73b72383ea75b0f050c1cb4adea0c02f362))

## [0.10.39](https://github.com/rtk-ai/icm/compare/icm-v0.10.38...icm-v0.10.39) (2026-04-30)


### Bug Fixes

* **deps:** restore vendored-openssl feature for cross-build pipeline ([#156](https://github.com/rtk-ai/icm/issues/156)) ([6493e87](https://github.com/rtk-ai/icm/commit/6493e8702ad284bd18bc8f5de54b45579e862aaf))

## [0.10.38](https://github.com/rtk-ai/icm/compare/icm-v0.10.37...icm-v0.10.38) (2026-04-30)


### Bug Fixes

* **deps:** audit batch 10 — drop tokio "full" + remove dead openssl dep ([#154](https://github.com/rtk-ai/icm/issues/154)) ([fbc3aa5](https://github.com/rtk-ai/icm/commit/fbc3aa514d56d2b56ebde133cff973a9f03c9ee8))

## [0.10.37](https://github.com/rtk-ai/icm/compare/icm-v0.10.36...icm-v0.10.37) (2026-04-30)


### Bug Fixes

* **docs,cli:** audit batch 9 — extract_every help text + 12 README count drifts ([#152](https://github.com/rtk-ai/icm/issues/152)) ([834ddd3](https://github.com/rtk-ai/icm/commit/834ddd3197c7ed259d746eccd485e650fdc0da2e))

## [0.10.36](https://github.com/rtk-ai/icm/compare/icm-v0.10.35...icm-v0.10.36) (2026-04-30)


### Bug Fixes

* **consistency:** audit batch 8 — auto-consolidate paths, embedding, cycles, feedback list ([#150](https://github.com/rtk-ai/icm/issues/150)) ([004458a](https://github.com/rtk-ai/icm/commit/004458a1831e757c630f475f345ddaf6abd5e671))

## [0.10.35](https://github.com/rtk-ai/icm/compare/icm-v0.10.34...icm-v0.10.35) (2026-04-30)


### Bug Fixes

* **robustness:** audit batch 7 — versions, honorifics, wake-up cap, UTF-8 slice ([#148](https://github.com/rtk-ai/icm/issues/148)) ([edc0d3b](https://github.com/rtk-ai/icm/commit/edc0d3b6404c65759813c0ac7566a1810c8ced9d))

## [0.10.34](https://github.com/rtk-ai/icm/compare/icm-v0.10.33...icm-v0.10.34) (2026-04-30)


### Bug Fixes

* **security,robustness:** audit batch 6 — PreToolUse chain bypass + 4 robustness gaps ([#146](https://github.com/rtk-ai/icm/issues/146)) ([49c9789](https://github.com/rtk-ai/icm/commit/49c978960ad7f5e878ffc44f74771b35fe20ac84))

## [0.10.33](https://github.com/rtk-ai/icm/compare/icm-v0.10.32...icm-v0.10.33) (2026-04-30)


### Bug Fixes

* **extract:** URL/path/version-aware sentence splitter ([#144](https://github.com/rtk-ai/icm/issues/144)) ([cde26df](https://github.com/rtk-ai/icm/commit/cde26df910adc5a92fe6f22af782e42f42146a8e))

## [0.10.32](https://github.com/rtk-ai/icm/compare/icm-v0.10.31...icm-v0.10.32) (2026-04-29)


### Bug Fixes

* audit batch 1 — security, panics, and cross-platform paths ([#141](https://github.com/rtk-ai/icm/issues/141)) ([181c6dd](https://github.com/rtk-ai/icm/commit/181c6dd4b051b48165ef1eae4132710da576013b))

## [0.10.31](https://github.com/rtk-ai/icm/compare/icm-v0.10.30...icm-v0.10.31) (2026-04-29)


### Bug Fixes

* **cli:** honor XXX_HOME env vars and move Copilot hooks to user dir ([#138](https://github.com/rtk-ai/icm/issues/138)) ([0647926](https://github.com/rtk-ai/icm/commit/0647926e5c8969f5cd0c21455bcafe7a6b66070c))

## [0.10.30](https://github.com/rtk-ai/icm/compare/icm-v0.10.29...icm-v0.10.30) (2026-04-29)


### Features

* **hook:** add SessionEnd handler so /exit and /clear flush memories ([#132](https://github.com/rtk-ai/icm/issues/132)) ([95cd969](https://github.com/rtk-ai/icm/commit/95cd969b2ef5663dab5c8c2fcdc085f8f5c59561))

## [0.10.29](https://github.com/rtk-ai/icm/compare/icm-v0.10.28...icm-v0.10.29) (2026-04-29)


### Bug Fixes

* **cli:** convert remaining &PathBuf params to &Path (clippy::ptr_arg) ([dcf45fb](https://github.com/rtk-ai/icm/commit/dcf45fbbe2ea70475ab25f670e46468cbeebd6a3))
* **cli:** list 'hook' as a valid --mode value in icm init --help ([9a54782](https://github.com/rtk-ai/icm/commit/9a5478296777e30f2fa91eb6fa68725efec41154))
* **cli:** list 'hook' as a valid --mode value in icm init --help ([10a7aaf](https://github.com/rtk-ai/icm/commit/10a7aaf8d7e74d7106084f4430bd25514c504b06))
* **cli:** satisfy clippy::ptr_arg on detect_tool's vscode_data param ([d733e54](https://github.com/rtk-ai/icm/commit/d733e541c3e00c9225fdae19d134e0125a0b3b3e))
* **hook:** filter recall_context by project to stop cross-project leakage ([#130](https://github.com/rtk-ai/icm/issues/130)) ([3af4e91](https://github.com/rtk-ai/icm/commit/3af4e91986c1c0f90464d2e3f0925abb66776b26))

## [0.10.26](https://github.com/rtk-ai/icm/compare/icm-v0.10.25...icm-v0.10.26) (2026-04-18)


### Features

* **init:** add --force flag and doctor command for hook hygiene ([#116](https://github.com/rtk-ai/icm/issues/116)) ([2c769f9](https://github.com/rtk-ai/icm/commit/2c769f94958e30ba8a211e73b6c7e361cf3ad901))

## [0.10.25](https://github.com/rtk-ai/icm/compare/icm-v0.10.24...icm-v0.10.25) (2026-04-16)


### Bug Fixes

* **cli:** apply truncate_at_char_boundary to remaining byte-slicing sites ([#113](https://github.com/rtk-ai/icm/issues/113)) ([17ba38c](https://github.com/rtk-ai/icm/commit/17ba38cd1b640794b357b0b28aab563690003ef1))
* **hook-prompt:** don't panic on multi-byte UTF-8 query truncation ([#111](https://github.com/rtk-ai/icm/issues/111)) ([16b9631](https://github.com/rtk-ai/icm/commit/16b963127f1be87f482eb0a609507a6dd010e17f)), closes [#110](https://github.com/rtk-ai/icm/issues/110)

## [0.10.24](https://github.com/rtk-ai/icm/compare/icm-v0.10.23...icm-v0.10.24) (2026-04-13)


### Features

* verbatim transcripts — sessions + messages (refs [#107](https://github.com/rtk-ai/icm/issues/107)) ([#108](https://github.com/rtk-ai/icm/issues/108)) ([85cad66](https://github.com/rtk-ai/icm/commit/85cad663a36d05c23a71f8180a1fee85d038119b))

## [0.10.23](https://github.com/rtk-ai/icm/compare/icm-v0.10.22...icm-v0.10.23) (2026-04-12)


### Bug Fixes

* **upgrade:** refuse to upgrade Homebrew-managed binary ([#105](https://github.com/rtk-ai/icm/issues/105)) ([d6a90e5](https://github.com/rtk-ai/icm/commit/d6a90e53616f39062db48d42804797b79ece049d))

## [0.10.22](https://github.com/rtk-ai/icm/compare/icm-v0.10.21...icm-v0.10.22) (2026-04-12)


### Features

* **security:** add SHA256 checksum verification + icm upgrade --apply ([#103](https://github.com/rtk-ai/icm/issues/103)) ([3aa18b1](https://github.com/rtk-ai/icm/commit/3aa18b12c78ce63d16d411df9d2751365742e38d))

## [0.10.21](https://github.com/rtk-ai/icm/compare/icm-v0.10.20...icm-v0.10.21) (2026-04-12)


### Bug Fixes

* persist hook counter in SQLite instead of /tmp file ([#101](https://github.com/rtk-ai/icm/issues/101)) ([a256a85](https://github.com/rtk-ai/icm/commit/a256a85e49bcdb0bebe2d325110bb9f58b9d9790))
* **zed:** use correct settings format ([#88](https://github.com/rtk-ai/icm/issues/88)) ([0dd366d](https://github.com/rtk-ai/icm/commit/0dd366d7834acebe662593c4640bbb0ccc8aaa5c))

## [0.10.20](https://github.com/rtk-ai/icm/compare/icm-v0.10.19...icm-v0.10.20) (2026-04-12)


### Features

* add web dashboard with Svelte frontend ([#99](https://github.com/rtk-ai/icm/issues/99)) ([d3ea043](https://github.com/rtk-ai/icm/commit/d3ea04317127248359bd16724b43a72b3eb35348))

## [0.10.19](https://github.com/rtk-ai/icm/compare/icm-v0.10.18...icm-v0.10.19) (2026-04-12)


### Features

* add Continue.dev MCP + Aider CLI support ([#95](https://github.com/rtk-ai/icm/issues/95)) ([1087917](https://github.com/rtk-ai/icm/commit/10879172c4a390143f9ca0d03a213124471e31f5))

## [0.10.18](https://github.com/rtk-ai/icm/compare/icm-v0.10.17...icm-v0.10.18) (2026-04-12)


### Bug Fixes

* improve recall coverage for Claude and Codex agents ([#93](https://github.com/rtk-ai/icm/issues/93)) ([1e7c562](https://github.com/rtk-ai/icm/commit/1e7c562e4134c9f447334190802f6c6b044526b4))

## [0.10.17](https://github.com/rtk-ai/icm/compare/icm-v0.10.16...icm-v0.10.17) (2026-04-12)


### Features

* add graph-aware recall, auto-linking, and multi-tool hooks ([#91](https://github.com/rtk-ai/icm/issues/91)) ([20ae926](https://github.com/rtk-ai/icm/commit/20ae9264e44509109a38d38f9fbc5734c3e4a597))

## [0.10.16](https://github.com/rtk-ai/icm/compare/icm-v0.10.15...icm-v0.10.16) (2026-04-11)


### Features

* add SessionStart Claude Code hook that injects wake-up pack ([#86](https://github.com/rtk-ai/icm/issues/86)) ([23692e2](https://github.com/rtk-ai/icm/commit/23692e2caebb9f27bb06655a739e04c3e6e785ac))

## [0.10.15](https://github.com/rtk-ai/icm/compare/icm-v0.10.14...icm-v0.10.15) (2026-04-11)


### Features

* add `icm wake-up` command + `icm_wake_up` MCP tool ([#84](https://github.com/rtk-ai/icm/issues/84)) ([51a1081](https://github.com/rtk-ai/icm/commit/51a1081a1b988a02686acc1a9d3b9988e26359a7))

## [0.10.14](https://github.com/rtk-ai/icm/compare/icm-v0.10.13...icm-v0.10.14) (2026-04-09)


### Bug Fixes

* preserve JSON key order in config files ([#80](https://github.com/rtk-ai/icm/issues/80)) ([4dc4e83](https://github.com/rtk-ai/icm/commit/4dc4e83bbfe00cd125f780229cbbcddb3ad6bbea))

## [0.10.13](https://github.com/rtk-ai/icm/compare/icm-v0.10.12...icm-v0.10.13) (2026-04-07)


### Features

* icm import — conversations from Claude, ChatGPT, Slack ([#78](https://github.com/rtk-ai/icm/issues/78)) ([6f036c8](https://github.com/rtk-ai/icm/commit/6f036c80cc120dd2561d8c8a8eb6200410f92c7e))

## [0.10.12](https://github.com/rtk-ai/icm/compare/icm-v0.10.11...icm-v0.10.12) (2026-04-07)


### Features

* add MCP icm_learn tool + forget --topic ([#72](https://github.com/rtk-ai/icm/issues/72)) ([#76](https://github.com/rtk-ai/icm/issues/76)) ([60420a9](https://github.com/rtk-ai/icm/commit/60420a96fc4757c7cd51cd4dfef37f7bb3ed62d8))

## [0.10.11](https://github.com/rtk-ai/icm/compare/icm-v0.10.10...icm-v0.10.11) (2026-04-07)


### Features

* add icm learn command — scan project into memoir knowledge graph ([#72](https://github.com/rtk-ai/icm/issues/72)) ([#74](https://github.com/rtk-ai/icm/issues/74)) ([0801e7f](https://github.com/rtk-ai/icm/commit/0801e7ff9239040bc0b69030fbb8a5237a8e422b))

## [0.10.10](https://github.com/rtk-ai/icm/compare/icm-v0.10.9...icm-v0.10.10) (2026-04-06)


### Features

* add recall-project and save-project commands ([#70](https://github.com/rtk-ai/icm/issues/70)) ([51185fe](https://github.com/rtk-ai/icm/commit/51185fe4614764794ae9b5fd7b0f028ae9a70c3e)), closes [#69](https://github.com/rtk-ai/icm/issues/69)

## [0.10.9](https://github.com/rtk-ai/icm/compare/icm-v0.10.8...icm-v0.10.9) (2026-04-06)


### Bug Fixes

* ensure OpenCode plugin update triggers release ([2f33879](https://github.com/rtk-ai/icm/commit/2f338791436c8f1ce4164348a835e0e5e95f8bf5))

## [0.10.8](https://github.com/rtk-ai/icm/compare/icm-v0.10.7...icm-v0.10.8) (2026-04-06)


### Bug Fixes

* rewrite OpenCode plugin with native @opencode-ai/plugin SDK ([#64](https://github.com/rtk-ai/icm/issues/64)) ([#65](https://github.com/rtk-ai/icm/issues/65)) ([a74a94d](https://github.com/rtk-ai/icm/commit/a74a94df5e878358b211b3968fa1e4f43c26373d))

## [0.10.7](https://github.com/rtk-ai/icm/compare/icm-v0.10.6...icm-v0.10.7) (2026-04-06)


### Bug Fixes

* lower extraction threshold + configurable settings ([#61](https://github.com/rtk-ai/icm/issues/61)) ([#62](https://github.com/rtk-ai/icm/issues/62)) ([f8f904d](https://github.com/rtk-ai/icm/commit/f8f904de3c631a9218da5f77b4c65c687886ab78))

## [0.10.6](https://github.com/rtk-ai/icm/compare/icm-v0.10.5...icm-v0.10.6) (2026-04-06)


### Features

* add Copilot/Windsurf CLI instructions + integration docs ([#55](https://github.com/rtk-ai/icm/issues/55)) ([344df6a](https://github.com/rtk-ai/icm/commit/344df6a3935a4da2157c33868708a4a27d9d321b))


### Bug Fixes

* JSONC parsing in init + OpenCode plugin extraction ([#57](https://github.com/rtk-ai/icm/issues/57), [#58](https://github.com/rtk-ai/icm/issues/58)) ([#60](https://github.com/rtk-ai/icm/issues/60)) ([a3a7967](https://github.com/rtk-ai/icm/commit/a3a796717ff815dcc8456fb41811169b8b2d56ef))

## [0.10.5](https://github.com/rtk-ai/icm/compare/icm-v0.10.4...icm-v0.10.5) (2026-03-21)


### Bug Fixes

* comprehensive audit fixes — security, performance, tech debt, tests ([#51](https://github.com/rtk-ai/icm/issues/51)) ([c3555c9](https://github.com/rtk-ai/icm/commit/c3555c9bdceb2d66829a724a7cd4aeb6bb0c6c52))

## [0.10.4](https://github.com/rtk-ai/icm/compare/icm-v0.10.3...icm-v0.10.4) (2026-03-21)


### Features

* add .deb and .rpm packages, drop Windows ARM64 ([#47](https://github.com/rtk-ai/icm/issues/47)) ([c7f8775](https://github.com/rtk-ai/icm/commit/c7f87750a78d91907757e02a3e0a7fa2caa79d5e))

## [0.10.3](https://github.com/rtk-ai/icm/compare/icm-v0.10.2...icm-v0.10.3) (2026-03-17)


### Features

* make ICM store instructions mandatory with explicit triggers ([7a60af3](https://github.com/rtk-ai/icm/commit/7a60af33d3bbc87760e89886f71e631c882166a2))
* mandatory ICM store triggers for all AI tools ([2d0298a](https://github.com/rtk-ai/icm/commit/2d0298a19bbe549f07aff96ab9ced11c6432f58d))

## [0.10.2](https://github.com/rtk-ai/icm/compare/icm-v0.10.1...icm-v0.10.2) (2026-03-17)


### Bug Fixes

* blob validation, Vec pre-alloc, replace collect-all-topics N+1 ([9a8a435](https://github.com/rtk-ai/icm/commit/9a8a435016d3a7ae4c098457d2203786b09df0bf))
* harden input bounds, clamp confidence, deduplicate helpers ([faa3651](https://github.com/rtk-ai/icm/commit/faa36514392c0e95c36543199bf53b95e5fea2be))


### Performance Improvements

* fix N+1 queries in memoir operations and dedup inject_claude_hook ([161900b](https://github.com/rtk-ai/icm/commit/161900b71a40cd5e41584305fb244757bf77c0b1))

## [0.10.1](https://github.com/rtk-ai/icm/compare/icm-v0.10.0...icm-v0.10.1) (2026-03-16)


### Features

* add CLI commands for all MCP-only tools (update, health, feedback) ([#16](https://github.com/rtk-ai/icm/issues/16)) ([157b3e0](https://github.com/rtk-ai/icm/commit/157b3e0a7439f0e05950c3b0d9b2a26fa9075bc8))
* add conversational extraction patterns for PreCompact ([#27](https://github.com/rtk-ai/icm/issues/27)) ([b621895](https://github.com/rtk-ai/icm/commit/b6218952dab5960d713b1e3b05370a4591b90f72)), closes [#11](https://github.com/rtk-ai/icm/issues/11)
* add executable actions to TUI dashboard ([#31](https://github.com/rtk-ai/icm/issues/31)) ([56a0811](https://github.com/rtk-ai/icm/commit/56a0811858a2a7c2ed5166d1b4ba1c380cf2627c))
* add interactive TUI dashboard (icm dashboard / icm tui) ([#30](https://github.com/rtk-ai/icm/issues/30)) ([085204a](https://github.com/rtk-ai/icm/commit/085204aeaa227325d03f077132a8369afe8bb9c6)), closes [#21](https://github.com/rtk-ai/icm/issues/21)
* add OpenCode plugin for auto-extraction (layers 0/1/2) ([#28](https://github.com/rtk-ai/icm/issues/28)) ([1764a22](https://github.com/rtk-ai/icm/commit/1764a22e4ab4b594fbc46a0d91d8ad1b3bbe34e1)), closes [#14](https://github.com/rtk-ai/icm/issues/14)
* add PreToolUse hook for CLI-first multi-tool support ([#17](https://github.com/rtk-ai/icm/issues/17)) ([f6f32c7](https://github.com/rtk-ai/icm/commit/f6f32c7407155725e239a50d6a6fd2115ed28767))
* add RTK Cloud sync for shared memories ([4943141](https://github.com/rtk-ai/icm/commit/4943141b075629ad0c7a5a97bb6627136091a4f2))
* auto-consolidation, agent memory scope, pattern extraction ([c2cbea9](https://github.com/rtk-ai/icm/commit/c2cbea94c074a86a9806a641af9d00eef48e706a))
* compact mode on by default, shorter MCP instructions ([60cc469](https://github.com/rtk-ai/icm/commit/60cc46984f6533f0153d239b3e22906794136190))
* full Rust hooks, no shell scripts ([#18](https://github.com/rtk-ai/icm/issues/18)) ([caebfd1](https://github.com/rtk-ai/icm/commit/caebfd1226956fa2a01e8a1cc63f9bbe8801da6c))
* install all 3 hook layers via icm init --mode hook ([#26](https://github.com/rtk-ai/icm/issues/26)) ([d79e1bc](https://github.com/rtk-ai/icm/commit/d79e1bc0c6acda4816852e3b5d0de45f27c189ee)), closes [#9](https://github.com/rtk-ai/icm/issues/9)
* memoir graph export (JSON, DOT, ASCII, AI) with confidence levels ([#24](https://github.com/rtk-ai/icm/issues/24)) ([f548fe5](https://github.com/rtk-ai/icm/commit/f548fe5bd267ac9f875003d85ef0458446b3b6f3))
* RTK Cloud compat — X-Org-Id header, rtk-pro credential fallback, email login ([d13a469](https://github.com/rtk-ai/icm/commit/d13a4691a6af3963ea344b20296f29b7ca063296))
* RTK Cloud sync compatibility ([bb1b2dc](https://github.com/rtk-ai/icm/commit/bb1b2dcc65b495c102690d3279b753de10f704ec))
* write ICM instructions to each tool's native file ([#19](https://github.com/rtk-ai/icm/issues/19)) ([b786240](https://github.com/rtk-ai/icm/commit/b7862406cbe4e11cc6c717bc3277ee8d8393b446))


### Bug Fixes

* add opt-out for embedding model download ([#25](https://github.com/rtk-ai/icm/issues/25)) ([5334d45](https://github.com/rtk-ai/icm/commit/5334d45e220914a2f993b600672a8761dccd1b41)), closes [#8](https://github.com/rtk-ai/icm/issues/8)
* cross-platform config path (Windows/Linux/macOS) ([12aede9](https://github.com/rtk-ai/icm/commit/12aede99a9e2cfc109a1906d7576409aff37f026))
* cross-platform credentials path and password input ([09188f3](https://github.com/rtk-ai/icm/commit/09188f331fbb55ea514aa87b2a97dc4a061cda9f))
* improve extract fact scoring for dev tool outputs ([#3](https://github.com/rtk-ai/icm/issues/3)) ([037dfc4](https://github.com/rtk-ai/icm/commit/037dfc4994a2f5aea1381584e0a216d2d057e738))
* use correct Zed context_servers format (command.path instead of flat command) ([f2c0ea6](https://github.com/rtk-ai/icm/commit/f2c0ea6dba465d4cc4193cc28dbfbca955da2a16))
* use cross-platform config path via directories crate ([a292ee9](https://github.com/rtk-ai/icm/commit/a292ee9b2303893224acea802ac94f78decd05c4)), closes [#22](https://github.com/rtk-ai/icm/issues/22)
