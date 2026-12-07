# Business rules
## BR-038 Magic TDX historical-bar cardinality error contract
Every normalized Magic TDX historical-bar path must report an exact-page
cardinality mismatch as the structured `HistoricalBarCardinality` error. The
error binds the total normalized request, current wire offset, exact current
page limit and actual decoded row count. Callers may derive the available
cardinality only with checked `offset + actual` arithmetic and only when the
error's total request equals the rejected request. Callers must not parse
display text to recover those fields. A short, empty or oversized page rejects
the complete normalized request before provenance or `DataBatch` creation;
completed earlier pages remain transport audit evidence, not successful
provider output.

## BR-036 Magic TDX normalized historical-bar exact pagination
The normalized Magic TDX `HistoricalBars` operation honors the full positive
`BarsRequest.limit` `u16` domain while every wire request remains at or below
`MAX_KLINE_COUNT=800`. Pages use exact offsets from the newest page toward
older history. Every page must succeed with its exact requested cardinality;
an empty, short, oversized, malformed or failed page rejects the entire
request and never yields a partial `DataBatch`. Older pages precede newer
pages in the complete sequence while source order inside each page is
preserved. The complete sequence then passes BR-022 validation for duplicate
or non-increasing times and all structural fields. Provenance, observation
time and the shared record/batch identity are created only after all pages are
complete and valid. Blocking, Smart, Direct and async normalized Providers
share these semantics; downstream callers must not implement Provider-specific
TDX pagination.

## BR-032 Security lifecycle atomic evidence
Listing dates and corporate actions may authorize historical price-continuity
exceptions only through provider-neutral records with exact instrument
identity, validated source dates, record evidence and atomic batch provenance.
TDX finance `ipo_date` and raw XDXR DTOs are not consumer contracts. A listing
date must be a calendar-valid non-future `YYYYMMDD` from the matching finance
packet. Corporate-action records must use normalized status and terms; only an
implemented action with an exact effective date can explain a discontinuity.
Unknown categories, proposed/cancelled actions, invalid values, identity or
batch conflicts, duplicates, unordered/partial packets and transport failure
fail explicitly. Source-proven empty is distinct from unavailable. Local
observation time, effective date, security-code prefixes and downstream
mutable caches must not be presented as provider source evidence.
Every normalized response exposes an explicit `admission_as_of` calendar date;
coverage and effective dates later than that boundary fail, and Router binds
the same date as policy rather than trusting a Provider-selected future date.

## BR-033 Strict source-time freshness
Realtime freshness is measured only from a provider-supplied, parseable
`source_at`; local `observed_at`, fetch completion time and cache insertion time
must never substitute for it. A strict quote route validates batch and record
timestamps, rejects missing, malformed, future, inconsistent or mixed times and
uses the oldest record time for admission. During continuous trading a configured
five-second policy accepts age exactly five seconds and rejects any greater age.
Pre-open, lunch break, post-close, replay and historical use an explicitly
different policy. A source without trustworthy provider time, including current
TDX quote packets, remains eligible only for routes that do not require the strict
freshness contract.

## BR-034 Full-market ranking and breadth evidence
Every instrument ranking row retains normalized instrument code and the
source-supplied name together, an explicit metric and unit, source session/date,
continuous unique rank and atomic evidence. Full-market claims additionally
prove the requested Shanghai, Shenzhen and Beijing universe coverage, pagination,
unique identity, ordering and a bounded source-time skew before applying a caller
limit. A composed multi-request snapshot reports its coverage and maximum skew
and must not be labelled an atomic provider ranking. Market breadth uses a
separate typed snapshot: valid count equals up plus down plus flat, limit-up/down
sets are subsets of valid instruments, and every derived value retains its input
evidence. Missing names, units, source times or coverage fail instead of becoming
successful partial rankings.
For the composed breadth snapshot, `maximum_source_skew_millis` is the skew of
the dynamic quote records. Universe and limit-pool sources publish date-level
coverage only; their exact evidence is retained but must not be promoted from a
date or local fetch time into a fabricated intraday source instant.

Provider Top-N ranking is a separate, explicitly narrower contract. It may
accept only one provider-ordered response page within the source's proved page
cap, and it must retain the provider-declared total, exact inspected row count,
continuous locally assigned source-response ordinal, selected-row metric
completeness, every record's `latest_trading_date`, and one exact batch
identity. It must not claim complete-universe coverage, synthesize a common
source time, feed market breadth, or be routed through the complete-universe
ranking type. Post-close admission additionally binds every selected
latest-trading date to the exact requested China trading date. A request date
later than the current Asia/Shanghai date fails before transport. Acquisition
on the requested date requires both start and post-response observation at or
after 15:35. A later calendar-date capture is admitted at any time only when
every selected `f297` still equals the exact requested trading date; this
proves the provider's latest settled session, not arbitrary historical
retrieval. Capture before the requested date and a response crossing its
capture-calendar midnight are rejected. Per-security quote/update time and
latest-trading date must not be promoted to the ranking metric's source time;
Top-N batch evidence therefore has no `source_at` and is not eligible for
generic realtime freshness. Each metric has an independent Top-N capability
and remains unsupported until its own bounded live probe passes. Existing
full-market ranking capabilities remain false. A concrete admitted route must
construct its production provider client inside the composition layer and
must not expose client/transport injection; the provider-neutral Core trait
and Router primitives alone are not an admission witness, and
downstream-local wrappers must not impersonate a provider identity or
capability. The deterministic Top-N batch identity must bind the metric,
trading date, exact limit, admitted filter identity, post-response observation
time and a SHA-256 digest of the canonical response. Canonicalization sorts
object keys, length-prefixes scalar and container boundaries, and preserves
array/source order. Different metrics or normalized response contents must not
share an identity; JSON whitespace or object-key order alone must not change
it. Random values and locally fabricated `source_at` values are prohibited.

The gRPC `MarketRankings` operation is a second narrow contract over one bounded
Eastmoney HTTPS response. It requires every selected row to contain an exact
security identity, non-empty source name, metric, unit, continuous source rank
and positive provider timestamp. It retains the provider-reported universe size
and actual first-page row count, but does not claim complete-universe pagination,
cutoff-tie completeness or a common source instant.

## BR-035 Licensed and authenticated data boundaries
The complete Level-2 opening-auction contract requires provider-backed matched price,
previous close, change, matched quantity and amount, unmatched bid and ask
quantities, volume ratio, exact instrument identity and provider source time.
Ordinary quotes, trades and public HTML must not be used to infer unmatched
queues or fabricate source time. The narrower gRPC `Auctions` observation may
advertise only one-response source-returned matched quantity in shares and
matched amount in CNY for one exact equity and source date. Level-2-only fields
remain explicit `null`; this does not promote the complete Core auction
capability. Broker cash, positions, orders and executions belong to a
separate authenticated account gateway. Browser cookies and logged-in page
scraping are not a production account API, and this workspace must not add a
downstream account path dependency.
The complete Level-2 auction conformance policy binds an explicit provider source name,
China trading date and `09:15:00..=09:25:00 +08:00` opening-auction window;
fresh continuous-session, closing-auction or wrong-date data fails even when
all numeric fields are present.

## BR-001 Quote request cardinality
Strict quote requests accept 1 through 60 instruments. `quotes_chunked` is the only API that may split a larger request.
## BR-002 Strict pagination
Strict paginated operations are atomic.
## BR-003 Pool and queue policy
Blocking defaults to five connections; async defaults to four.
## BR-004 Smart server policy
Smart selection orders eligible servers by observed health and latency.
## BR-005 Adaptive rate limits
The compatible schedule is 15/30/60 requests per second with a 200 request-per-second ceiling.
## BR-006 Cache policy
Caching is disabled by default and never relabels stale values as fresh.
## BR-007 Security metadata evidence
Exchange is represented explicitly, including Beijing. Board derivation is
reported as derived evidence; listing dates and price-limit rule versions stay
unavailable unless the provider supplies them. Beijing is never mapped to an
unverified Shanghai/Shenzhen provider market number.
## BR-008 Financial archive integrity
Financial manifest sizes are bounded allocation hints. HTTP framing plus ZIP
entry bounds, uncompressed size, and CRC are mandatory before parsing or cache
admission.
## BR-009 Public-provider capability admission
An optional public-web capability is advertised only after deterministic
contract tests and a bounded live probe both prove the normalized records,
source identity, source time when supplied, observation time and batch
identity. Authentication-gated or unverified families remain false and return
a typed `Authentication`, `Unsupported` or protocol error.

## BR-010 Public-provider request bounds and pacing
Every public-web request enforces its verified positive row bound before I/O.
Clones of one Provider client share the same request limiter. Where the source
contract requires pacing, request starts are serialized at no less than the
documented interval; HTTP 429 and limiter failure are explicit errors and do
not trigger an unpaced retry.

## BR-011 Public-provider duplicate identity
Within one atomic Provider batch, duplicate business identities are rejected
as protocol failures. The only admitted exception is semantic-search output:
rows with the same normalized security identity are collapsed to the
source-supplied highest score, with deterministic first-seen tie breaking.
No downstream consumer may deduplicate by display name.

## BR-021 Public-provider probe admission states
An advertised public-provider family satisfies a probe only as `admitted` or
source-evidenced `verified_empty`. Ordinary empty batches, incomplete quality,
issues, provenance mismatch, future or stale source time, duplicate identity,
unit inconsistency, and cross-field inconsistency fail explicitly.
`diagnostic_complete_unadmitted`, `skipped_missing_secret`, and `failed` never
promote or satisfy a capability.

## BR-022 TDX normalized bar atomicity
The provider-facing Magic TDX historical-bar operation returns only
provider-neutral `magic_market_core::Bar` records. Raw `SecurityBar` remains a
wire/protocol DTO and is not a second `HistoricalBars` contract. One request is
atomic: declared rows must decode completely; empty, oversized, duplicate,
non-increasing, structurally invalid or internally inconsistent sequences fail
explicitly. The adapter never sorts, deduplicates, fills or mixes fields. A
fixed adjacent-close percentage is not a provider-integrity rule: legitimate
IPO, relisting, resumption, corporate-action and market-price moves may exceed
20 percent, so the Magic TDX adapter must preserve such source rows after the
same structural and provenance checks instead of rejecting or rewriting them.
Consumers that require economic jump confirmation must enforce that policy at
their own evidence boundary; provider admission is not confirmation. TDX
source bar volume is converted from shares to Core lots by dividing by 100,
amount is preserved in CNY yuan, and every record must carry
`ProviderId::Tdx`, the exact source timestamp and the same non-empty batch
identity as batch provenance.

TDX may expose one newest in-progress intraday K-line row whose source label is
later than the local observation, including the morning-close placeholder
labelled `13:00`. The normalized operation may exclude that row and fetch one
additional older row only when the candidate is the sole newest future row, is
on the same Asia/Shanghai calendar date, uses a valid A-share session label,
and is no farther ahead than the lunch break plus one requested interval. The
discarded row must still pass timestamp and numeric structure validation. The
replacement remains an exact older TDX source row; it is never synthesized,
retimed or copied from another Provider. Multiple, unordered, cross-date,
out-of-session or farther-future rows reject the complete request. Blocking,
Smart, Direct and async normalized paths share this rule and still return the
exact caller cardinality in source order.

For `Day`, one newest row dated on the current Asia/Shanghai calendar day is a
forming bar before 15:00. The normalized operation validates and removes only
that single newest forming row, then fetches exactly one older row from the same
TDX source at the next offset. It never rewrites the row time, promotes local
observation time into source evidence, mixes Providers, or returns fewer rows.
At and after 15:00 the current-day row is evaluated as a completed candidate by
the ordinary atomicity checks.

## BR-023 TDX normalized current-session admission
Raw TDX current-minute and current-transaction packets are diagnostic evidence
only until the normalized provider or gateway verifies an active A-share
weekday session in Asia/Shanghai. Normalized current minute and trade requests
are admitted only during `09:30:00..=11:30:00` or
`13:00:00..=15:00:00`; weekends and weekday off-session windows fail before
transport and must not relabel a cached prior-session packet as current.
System-clock failure also fails closed. Requests carrying an explicit source
date bypass this wall-clock gate and continue through the historical endpoint.
This rule does not infer exchange holidays and does not fabricate a source
date.

## BR-024 Whole-market dragon-tiger disclosure admission
One whole-market dragon-tiger request has an explicit trading date and a
positive result limit of at most 100. "Market" in this rule means A-share
equities: the Provider applies the source's explicit equity security-type
filter, and a non-equity row that violates that filter fails rather than being
guessed from its display name. The Provider reads the bounded complete A-share
source day before local admission. Business identity is provider, security,
trading date and source entry ID (`TRADE_ID` for Eastmoney). Distinct source
entry IDs, including multiple reasons for one security/date, must remain
distinct. Fully equivalent duplicate records with one business identity are
stably collapsed to the first source occurrence; conflicting records with that
identity fail the atomic batch. Entries sort by present net amount descending,
then security identity and entry ID; missing net amount sorts last. The caller
limit is applied only after deduplication and sorting. Every admitted entry
must carry exactly five buy and five sell seats filtered by that entry's source
identity. A normalized seat's business identity is entry ID, side and source
order rank 1 through 5. Repeated display labels such as `机构专用`, and equal
source amounts, remain distinct when their side/rank differs; display text and
amounts are facts, not identity fields. Missing, extra, duplicate side/rank or
cross-entry seats fail explicitly; missing numeric fields are never rendered,
coerced to zero or replaced with textual numeric placeholders.

## BR-025 Sina official instrument-news admission
One Sina instrument-news request accepts one validated Shanghai or Shenzhen
A-share equity and a positive output limit of at most 200. The Provider builds
at most five official AllNewsStock HTTPS page URLs from the exact
exchange-prefixed symbol and never follows a page-supplied URL. Every page must
repeat that exact symbol in its server-rendered `page_symbol`, contain the
requested page marker, use the verified GBK-family HTML MIME, and expose a
non-empty company-news `datelist`. Every page remains source newest-first once
the source's own pinned placements are set aside: a row whose title the source
marks with a leading `[置顶]` is a pinned placement rather than a time-ordered
news row, so it is validated like any other source row -- identity, MIME,
published time and future-time all still hold -- and then excluded from
admission, from the newest-first check and from the page's time extrema, and it
can neither invert a page nor widen its window (measured 2026-09-23: `sz002131`
page 1 led with a pinned `2026-09-23 00:52` row above news rows dated from
`16:39` while pages 2 through 5 were clean, which failed that instrument's
30-minute calls with `instrument-news page is not newest-first`). That marker
never admits, identifies or reorders anything: instrument identity still comes
only from the validated request URL plus exact page marker, and an unmarked row
that inverts its page still fails. Sina may repeat an overlapping time window at
a page boundary; the newest and oldest
extrema of successive page windows must still be non-increasing. Valid overlap
is deduplicated and stably sorted by original publication time before the
inclusive start/end filter and limit are finalized. Pagination may stop for a
limit only after the current page's oldest timestamp proves that no later page
can outrank the retained limit: every later page lies strictly below the
current page's oldest row, so that extremum is the proof boundary, and a page
is never asked to prove itself redundant against rows it just contributed.
Canonical URL is the business
identity: fully equivalent duplicates are stably collapsed to the first source
occurrence, while title or published-time conflicts fail the atomic batch.
Equivalent duplicate comparison uses source facts only; different local
observation times across page requests do not create a source conflict. A
non-empty, identity-valid page whose records all fall outside the requested
inclusive date range returns a complete zero-record batch with page
observation time, batch identity and the newest fetched source-row time in
provenance. This is provider-proven empty, not source unavailability.
An official page-supplied `http` article URL may be normalized only by changing
the scheme to `https` after structured URL parsing proves a Sina-controlled
host; username, password and explicit port are forbidden, and host, path,
query and fragment remain unchanged. The normalized HTTPS URL is the stored
business identity. Missing, invalid or future provider time, non-Sina
canonical URLs, empty pages, wrong identity, ordering changes, redirects,
response/page bounds and an unresolved fifth-page continuation fail
explicitly. Instrument identity comes only from the validated request URL plus
exact page marker, never from title or body text. The retired `feed.mix`
pageid=155 path and the global pageid=153 feed are not fallbacks.

## BR-026 TDX board-membership atomic admission

One Magic TDX board-membership request accepts a non-empty set of equity instruments
(bounded by the reverse-request limit of 10,000) whose exchange identity is verified
by the code shape (Shanghai six-prefix codes, Shenzhen zero/three-prefix codes,
Beijing four/eight/920-prefix codes). Exact duplicate instruments fail; a six-digit
code paired with a conflicting exchange or asset identity fails before transport.
Unverified exchange shapes (for example non-920 nine-prefix codes) and non-equity
instruments are explicitly unsupported.

The Provider reads the complete `block_fg.dat` (industry) and `block_gn.dat`
(concept) source snapshots per request; a failed, empty, or structurally invalid
source read fails the whole request, and a reverse lookup that matches no board
fails rather than returning an empty batch. Duplicate source pairs fail the whole
request. Output is the intersection of the requested instruments with those sources,
ordered by source enumeration within each category as Industry then Concept.
`block_zs.dat` is not part of the admitted surface: it mixes index and region
semantics that Core cannot represent without mislabeling, so index and region boards
stay unsupported and `tdx:index:` identities are rejected until that family is
separately admitted.

Board identity is `tdx:industry:<blockname>` for `block_fg.dat` boards and
`tdx:concept:<blockname>` for `block_gn.dat` boards; display name is the exact block
name. The TDX arm of `BoardConstituents` accepts only these two identity prefixes; Region,
Unknown, and index identities are rejected there. The Eastmoney arm accepts only
`BK####` codes and serves `category=Unknown` with no source time
(`docs/integrations/eastmoney-board-constituents.md`). `BoardDirectory` serves the Industry and Concept
families with per-board member counts; Region and Unknown categories are rejected.
Names are never fuzzily classified as Region, Industry, or Concept. All records carry
`ProviderId::Tdx`, the same local observed time and a batch ID of
`tdx-block-files:<family>:<observed-time>` derived from that observation. TDX supplies
no provider time for these sources, so both batch and record `source_at` remain
absent; local observation time must not masquerade as source time.

本规则只约束 Tdx provider；东财 provider 的名称型身份与边界见 BR-073。

## BR-027 CNInfo whole-market announcement discovery
One CNInfo whole-market announcement request has an inclusive start/end date
range and a positive result limit of at most 300. The Provider must use the
source's native market-list operation with an empty `stock` selector. It must
not enumerate instruments or relabel a per-instrument announcement operation
as whole-market discovery.

Remote requests use a fixed page size of 30. Every fetched page must have
complete and mutually consistent `totalAnnouncement`, `totalRecordNum`,
`totalpages`, `hasMore`, row-count and page-boundary evidence. Those values
must remain stable across pages. CNInfo's `totalpages` is the source's integer
quotient `totalAnnouncement / pageSize`, not a conventional page count; the
Provider separately derives the actual request-page count with ceiling
division and validates `hasMore` against consumed rows. The Provider validates complete source pages
until it has the requested number of unique records or consumes the declared
source total. The caller limit is applied only after complete-page validation,
stable source-order deduplication and conflict checks. Equivalent duplicate
announcement IDs collapse to the first source occurrence; conflicting rows
with one announcement ID fail the atomic batch. Source newest-first order is
preserved and publication times must not increase across or within pages.

A bounded source prefix or caller-truncated output is explicitly incomplete,
even when every inspected page is valid. Complete output requires declared
source exhaustion, no caller truncation and no equivalent duplicate overlap;
an overlap can displace another declared source row and therefore cannot prove
complete unique coverage. Valid incomplete output retains records, provenance
and quality issues. This differs from a missing, malformed or failed requested
page, which still rejects the query. Version 2 gRPC coverage envelopes retain
declared, raw, unique and returned counts, terminal hasMore, ordered page
request/response hashes, exact request ID and original request-byte SHA-256.
Version 1 record/request shapes remain unchanged; both versions obey the
same strict completeness rule. Verified empty proves only the native CNInfo
date-range query, not an exchange-wide event universe or revision finality.

Every record requires the source-supplied announcement ID, security code,
organization ID, publication time and exact `pageColumn`. `SHMB` and `SHKCP`
map to Shanghai equity, `SZMB` and `SZCY` map to Shenzhen equity, and `BJS`
maps to Beijing equity. Unknown or contradictory source identity fails; codes
are never assigned to an exchange by numeric-prefix guessing. The exact
provider publication timestamp is both `published_at` and record
`source_at`. Canonical detail and optional PDF URLs use only validated
source-supplied identity and safe CNInfo HTTPS paths.

A source response with all total fields equal to zero, `totalpages=0`,
`hasMore=false`, and no rows is a complete verified-empty batch with
provenance. Missing metadata, inconsistent totals, an empty non-zero page,
page drift, truncated pagination, transport failure or schema drift is an
explicit error and never becomes an empty batch. Router acceptance of a
complete empty batch is opt-in and disabled by default so existing routes keep
their prior failover behavior.

## BR-028 Eastmoney limit-pool completeness
Every Eastmoney limit-pool response must retain and validate the source
`data.tc` total before admission. `tc` must be a non-negative integer and may
not be smaller than the returned `pool` row count. A batch is complete only
when `tc` equals the number of validated unique pool rows. If `tc` is larger,
the Provider returns the validated rows with an explicit incomplete-quality
issue; it must not relabel a caller-bounded page as a complete whole-market
pool.

Source-proven empty is admitted only when `tc=0`, `pool` is an empty array,
`qdate` is present and equals the requested trading date. A missing `tc`,
missing or null `pool`, duplicate source instrument identity, inconsistent
date, or contradictory total is a protocol failure. The request limit remains
a transport bound; whole-market consumers must require a complete quality
report before applying any display or selection limit.

## BR-029 TDX connection-pool lifecycle
Closing a TDX connection pool while guards are active closes and removes only
idle connections. Active guards retain their reservation until return and are
tagged with an opaque pool generation; a guard from a generation invalidated
by `close_all` is closed and removed, never reinserted. Failed connect or
handshake attempts must release their pre-I/O reservation. Pool counter
transitions are checked so guard destruction cannot panic or poison the mutex.
A send, response-header, response-body, or decompression failure invalidates
the borrowed connection, marks the client disconnected, and rotates the next
bounded retry to a different eligible TDX endpoint. A failed transport must
never return to the idle pool or cause all retries to replay on the same node.
The observable steady-state invariant is `total == idle + active`.

## BR-012 Public financial-news access boundary
Jin10 admission is limited to unlocked public type-0 flashes and type-2
articles belonging to at least one source news channel 1/2/3; channel-5-only
promotion slots are excluded. Protected details are never requested or
decrypted. Jin10 economic-calendar parsing is diagnostic-only: the provider
retired its free calendar/API embedding service on 2025-12-01, and a rolling
flash window must never be represented as a complete calendar. The Paper admission is limited to native articles on
finance channel `25951`; any row with a non-empty external `link` is omitted
even when both forward flags claim native content, and is never relabeled.
The Paper `published_at` preserves the exact millisecond instant carried by the
raw `pubTimeLong` evidence. Neither source may infer structured security identity
from text.

## BR-013 Full-market discovery completeness
Full-market announcement and dragon-tiger discovery must read and validate the
source-declared complete result set before applying an exchange filter or caller
limit. Page totals, page counts, stable source identities and requested dates
must agree. Every returned stock row must retain both its normalized instrument
code and the source-supplied instrument name; a missing name is a protocol or
router quality failure.

## BR-014 Board membership provenance
TDX board directories and constituents are produced only from validated
`block_fg.dat` and `block_gn.dat` records. Board identities include category and
source name, duplicate board/member pairs fail, and reverse membership never
returns an unrequested instrument. TDX block packets do not contain stock names;
consumers that display names must join a separately sourced
`SecurityMetadataProvider` result through `join_board_membership_names` and
retain both evidence records. Missing names, extra metadata identities and
incomplete metadata coverage fail.

## BR-015 Global index and FX snapshots
Global-index and foreign-exchange requests are non-empty, bounded and
duplicate-free. Sina packets are accepted only at exact requested cardinality,
after GB18030 decoding and source-symbol validation. Missing or non-finite
values fail; FX source date/time is retained, while index source time remains
absent when the packet does not provide one.

## BR-016 Official policy admission
Official policy documents use only the credential-free State Council search
endpoint and canonical `www.gov.cn` document URLs. Only the `gongwen` and
`bumenfile` categories are admitted. Category identity, publication date,
document identity, requested range, duplicates, response bounds and one-second
pacing are mandatory.

## BR-017 Research document body integrity
Research-document retrieval must bind the requested report identity to the
exact source PDF URL. The production transport accepts only HTTPS
`pdf.dfcfw.com`, `application/pdf`, a `%PDF-` header and a body no larger than
32 MiB. HTML, redirects, identity disagreement and truncated or oversized
documents remain explicit failures.

## BR-018 Calendar source evidence
Economic releases preserve source indicator identity, country, schedule,
release time, previous/consensus/actual/revised values and importance; numeric
zero is not absence. CFFEX delivery-event diagnostic candidates are accepted
only from an official notice naming the requested contract month, all four
IF/IH/IC/IM products, their exact date and delivery-settlement-price wording.
If the notice does not independently state the settlement method, the
normalized method remains `NotProvided`; it is not inferred from a settlement
price. The notice publication date is retained as source-time evidence; the
delivery date is not substituted for publication time. If the notice does not
independently state the last trading date, that field remains absent rather
than being copied from the delivery date. Formula-only calendar inference is
prohibited. The production capability remains false and the production trait
returns `Unsupported` until BR-009 live admission succeeds. A successful
diagnostic must use the `diagnostic_probe_status` and
`diagnostic_complete_unadmitted` markers and must not emit the production
`live_probe_status=passed` marker.

## BR-019 Strict 15:35 post-close ranking
The post-close fund-flow ranking accepts only the current China trading date
at or after 15:35 Asia/Shanghai. Every row must contain a source instant whose
calendar date equals the request, code and stock name, main-net amount and
percentage, a unique source market identity, non-increasing main-net amount and
contiguous rank. Per-security source instants may differ because the public
ranking response is a locally observed post-close snapshot rather than one
provider-declared atomic source instant. One batch therefore uses the current
local `observed_at`; it sets batch `source_at` only when all record source
instants are identical and otherwise leaves it absent. Record source instants
remain unchanged. The Provider and router both require exact caller cardinality;
pre-window, wrong-date, unordered, duplicate or partial batches fail instead of
being relabelled as the requested ranking. This contract is not eligible for
BR-033 realtime freshness and does not prove full-market pagination or breadth.

## BR-020 Eastmoney rolling finance news
Eastmoney global latest news is admitted only from the exact first page at
`https://roll.eastmoney.com/finance.html`. The Provider validates the complete
`#artList` before applying a caller limit of at most 20. Every row must be in
the source `财经` category, use a calendar-valid newest-first minute timestamp,
have matching attribute/visible titles, and use a unique numeric article ID at
the canonical `/a/<id>.html` path on exactly `finance.eastmoney.com`,
`global.eastmoney.com`, `biz.eastmoney.com`, `stock.eastmoney.com`,
`fund.eastmoney.com`, `futures.eastmoney.com`, `bond.eastmoney.com`,
`bank.eastmoney.com`, `forex.eastmoney.com`, or `hk.eastmoney.com`. These hosts are retained as
metadata links only and are not fetched by this operation. The public page does
not provide structured security identity, so records keep an empty instrument
list and may not be presented as instrument news.

## BR-030 Yonhap Chinese RSS metadata boundary
The Yonhap Provider may read only one of the seven official simplified-Chinese
RSS endpoints per bounded request. It maps title, exact canonical article
identity and URL, publication time, channel and provenance only; summary and
content remain absent and article pages are never fetched. The complete feed
must pass exact endpoint, XML structure, required-field, unique-ID/URL,
newest-first and 100-row bounds before caller-limit truncation. Public global
news capability is scoped per fixed channel. The Economy endpoint is the only
production-admitted channel after two bounded live and three serial load
observations on 2026-08-16. The production constructor therefore selects
Economy. Every other explicit channel, including Rolling, remains diagnostic
and its trait call fails before I/O; the Rolling feed currently exceeds the
100-row complete-source bound. No channel admission widens another channel's
endpoint or resource limits.

## BR-031 WallstreetCN RSS metadata boundary
The WallstreetCN Provider may read only
`https://dedicated.wallstreetcn.com/rss.xml`. It may expose only title,
decimal article ID, exact canonical URL, publication time, publisher,
language, topic, and provenance. RSS descriptions, article bodies, media,
article-page fetching, undocumented APIs, authenticated content, storage,
caching, search indexing, and inferred instruments are prohibited.
`global_news` may be advertised only after two consecutive bounded
production-client live probes pass; otherwise the trait remains typed
`Unsupported` and only the explicit diagnostic path may access the feed.

## BR-037 EMQuant fake-bridge test isolation
Every executable fake bridge used by the Unix EMQuant integration suite is a
checked-in mode-100755 fixture below the crate's `tests/fixtures` directory.
The test process must not create, write, chmod, rename or delete a pathname
that it later executes. Default, timeout and malformed-response behavior use
separate immutable fixtures. Concurrent public clients may execute one fixture
only after the test verifies it is a regular executable file. Production
EMQuant discovery, command execution, timeout and normalization semantics
remain unchanged.

## BR-039 Official economic observation integrity
Provider-native namespace, code, region, frequency, period, unit, scale and
revision facts remain source-scoped. Missing is never zero, local fetch time is
never a release time, and any failed page or series invalidates the atomic
request.

## BR-040 Official rate and fixing identity
Benchmark tenor, percent unit, base/quote orientation, quotation base and
fixing date are mandatory source facts. DR007, R007, Shibor and LPR are not
interchangeable, and an official fixing is not a realtime quote.

## BR-041 SEC filing metadata-only access
SEC requests use official submissions hosts, a descriptive redacted
User-Agent, bounded pacing and atomic older-file composition. Normalized
records expose metadata and canonical links only and never download bodies,
attachments or XBRL facts.

## BR-042 Public financial-news metadata boundary
Xinhua Finance, Yicai and Securities Times records retain only first-party
title, ID, link, publisher, publication-time and topic metadata. Bodies,
descriptions, images, login state, cookies and inferred instruments are
prohibited.

## BR-043 TDX local-terminal observation admission

The optional local-terminal source is a separately authorized read-only path
and uses the existing `ProviderId::LocalTerminal`. It never impersonates
`ProviderId::Tdx`, changes an existing Router route, or starts from a library
constructor/default feature. Production discovery accepts exactly one running
TDX executable in the current Windows user/session. Its executable identity is
recorded as provenance; a bounded request to the fixed official loopback origin
then validates the implemented response schema. Missing, ambiguous,
architecture-incompatible, endpoint-unavailable or schema-incompatible clients
start no poller and expose no event listener. An updated executable hash is not
by itself a configuration error when the same fixed read schema still passes.

Every terminal data family is false by default. Admission independently proves
instrument identity, fields, units, source time where present, local observation
time, sequence semantics, entitlement, bounded resource behavior and reconnect
or reset rules. Local time never becomes provider source time; poll sequence
never becomes provider completeness. Rust obtains TQ data only through the
vendor-documented loopback HTTP endpoint at exact origin
`http://127.0.0.1:17709/`. The client disables proxies and redirects, accepts
no alternate host, port or path, sends only an explicit read-only method
allowlist, and enforces injected positive connect/read/write timeouts plus
request/response bounds. It neither loads nor calls vendor DLLs and never falls
back to Python. Endpoint availability alone does not admit a data family:
response schema, field identity, units, source time, latency, resource cost,
terminal-exit behavior and bounded live evidence must pass independently. The
source tree must not send account, cash, position, order, cancel or execution
methods, preserving BR-035.

For the explicit `EQUITY` monitoring watchlist, a six-digit code and exchange
label are request data, not source identity evidence. Before a new terminal
generation emits any market observation, the fixed loopback client reads the
vendor all-A-share universe with the exact read-only `get_stock_list` request
and validates a non-empty, bounded, duplicate-free canonical identity list.
Every watchlist member must be an exact member; a missing/malformed identity or
universe failure prevents polling. This validation is repeated after terminal
replacement and cannot promote a data-family admission.

## BR-044 Local anomaly evidence and continuity

Local anomaly events use `ProviderId::LocalAnalysis` and bind the exact admitted
`LocalTerminal` inputs, rule identity/version, time basis, instrument, stream
generation and checked sequence used to derive them. Reconnect, terminal exit,
rollback, overrun, date/session reset, rule revision or unproved ordering resets
affected windows and reports an explicit continuity state; none becomes a
successful empty observation. Replay is bounded, same-generation and
best-effort. Unavailable replay and slow-consumer loss are explicit. Replay
delivery time does not change event identity and replay must not be described as
at-least-once. Replay sizes, restart policy, watchlist bounds and throughput
defaults are selected only from shadow evidence, never from proposal values.
Until a provider source timestamp is independently proved, the anomaly envelope
uses the timestamp captured when the monitor obtained the triggering local
observation and declares `local_observation_time` as its time basis. Agent relay
time and gRPC delivery time do not replace that timestamp. `source_at` remains
absent and the local observation time cannot satisfy strict source freshness.
The framed message also carries the exact canonical instrument at top level;
Agent and gRPC filters must not infer it from a nested analysis payload or fall
back to a synthetic terminal-wide identity.

## BR-045 Versioned external gRPC boundary

The primary external protocol is versioned gRPC over HTTP/2 in a binary-only
leaf service. Core, Router and Provider crates remain transport-neutral and do
not depend on Protobuf or gRPC. Every read family has a closed operation identity
and a bounded request/response contract; callers cannot inject provider clients,
URLs, proxies, TLS policy, executable paths or arbitrary methods. Repository
admission and runtime availability are evaluated independently before Provider
I/O, and an RPC can never promote an unadmitted capability.

An external query may explicitly opt in to a repository-registered diagnostic
handler. Opt-in is false by default and cannot select URLs or arbitrary methods.
There is no default-readable exception: every repository-unadmitted operation
must fail before Provider I/O unless the request explicitly opts in. Every
diagnostic response remains `UNADMITTED`, is forced incomplete, and carries the
repository blocker. A missing diagnostic handler still fails before Provider
I/O. Transport success, returned records, and optional-field presence never
promote repository admission or runtime availability.

Blocking Providers execute behind an explicitly bounded blocking-worker gate,
not on a gRPC/Tokio worker. Every successful response preserves provider, batch,
completeness, source evidence, units, source time when supplied and local
observation time. Failures retain a typed safe reason and never become a
successful empty response. Non-loopback bind requires explicit remote enablement,
TLS and authentication; secrets are absent from payloads, errors and logs.

TDX observations are read only on the TDX host from the fixed official loopback
origin. A same-user Windows agent connects outward to the gRPC service and never
exposes port 17709. Price/amount/volume anomaly delivery is an ordered,
generation-bound server stream with bounded best-effort replay. Gap, rollback,
slow consumer, reconnect and unavailable replay are explicit; transport success
does not change the LocalTerminal or LocalAnalysis admission rows. The schema has
no account, cash, position, order, cancel or execution service.

## BR-046 Eastmoney Miaoxiang authenticated diagnostic boundary

The Eastmoney Miaoxiang Skills API is a separately authenticated, natural-language
query source. It is not a retry alias for the public `push2` family and its API key
is read only from the server process environment, redacted from `Debug`, errors,
logs, evidence and payloads. Calls use only the exact registered HTTPS origin and
path, a bounded JSON body, disabled redirects, bounded response bytes, positive
timeouts and shared one-request-per-second pacing.

Only exact, repository-owned query templates may be sent. External callers cannot
provide natural-language text, URLs, headers or indicator identifiers. A successful
HTTP/API response does not promote admission. Response identity, protocol type,
security or universe identity, source date, indicator labels, raw scalar
cardinality and observed unit metadata must match the requested diagnostic family.

Opening-auction observations use one fixed query and, while admitted, one result
table exposing source-returned volume in shares and amount in CNY. Matched price,
previous close, unmatched queues, volume ratio and provider time remain null
unless independently proved. That one-table shape is returned only for a **past
trading date**: on 2026-09-22 the same fixed query answered six past dates with
exactly one table carrying both metrics on the requested date, and answered the
current trading date with two per-metric `HQ` tables plus the previous day's
`DATA_BROWSER` table, so the current date can never satisfy the shape. A second,
independent blocker is the amount spelling: the source returns `14312202.68` and
`9427082.0`, which the all-digits auction parser rejects, while the breadth
parser already accepts a zero fraction. So the family is diagnostic only and
`MX_OPENING_AUCTION_ADMITTED` is false. Market-breadth production observations
use one fixed response containing listed total, up/down/flat and limit-up/down counts;
`valid = up + down + flat` and coverage are checked. One response proves
acquisition atomicity, while absent provider source instants keep source-time
skew `null` rather than fabricating zero.
These narrow records do not satisfy the complete Level-2 auction contract. Empty tables,
extra dates, identity mismatch, unit mismatch, malformed decimals or missing
required diagnostic fields fail explicitly rather than becoming a successful
empty or zero-filled record.

When the server process has a valid Key, the exact admitted breadth template is
a default-readable production operation and the auction template is reachable
only as an explicit diagnostic. `MoneyFlows` and `FundFlowSeries` retain their
separate public-provider production routes and the Miaoxiang variants remain
diagnostic. Without the Key, breadth stays repository-admitted but
runtime-unavailable and fails before Provider I/O, while the auction diagnostic
and the other unadmitted Miaoxiang families remain repository-unadmitted with an
explicit blocker.

## BR-047 TDX dynamic watchlist control

An authenticated external watchlist update replaces the complete global TDX
local-monitor watchlist; it is never an implicit append, subscriber-owned union,
or delivery-filter side effect. Entries are non-empty, ordered, duplicate-free
canonical `EQUITY:SH|SZ|BJ:NNNNNN` identities and must not exceed the positive
maximum advertised by the active Windows Agent. Invalid or oversized input and
the absence of an active Agent fail before configuration state changes.

Every changed list receives a checked monotonic revision and is sent only as a
typed command over the existing authenticated Agent stream. The Agent validates
it again, replaces only the fixed monitor's `--watchlist` argument, restarts that
monitor, and reconnects with a new terminal generation binding the applied
revision and ordered list. Replay and anomaly windows never span a watchlist
replacement. Desired and applied state remain distinct and externally visible;
an accepted/restarting response does not claim loopback health or source
availability. An identical list is idempotent. This control cannot change URLs,
methods, paths, thresholds, admission, or the BR-035 account/trading exclusion.

## BR-048 TDX production observation families

The exact official TQ-Local `Now`, `Volume` and `Amount` fields are independently
admitted only as observation-time price in CNY/share, cumulative volume in lots,
and cumulative amount in CNY. Admission requires the validated A-share universe,
fixed loopback origin and method allowlist, exact decimal/unit conversion,
bounded serial live evidence, process-generation resets, schema health and
bounded output behavior defined by BR-043.

Each raw field's admission marker is frame-local and may be true only when that
same frame carries its validated value. A missing or source-unavailable price or
volume remains absent and unadmitted without demoting an independent valid
family. A contradictory local frame is rejected before external forwarding and
forces a new monitor generation; no window or continuity state crosses that
restart.

The fast `get_pricevol` path sends one non-empty, duplicate-free, bounded
watchlist in one single-flight request. The response must contain exactly the
requested identity set; missing, additional, duplicated or malformed rows reject
the complete batch. Rows are emitted in request order with checked consecutive
bridge sequences and one shared local observation time. This batching changes
neither field admission nor source-time/completeness claims. The slower
single-symbol `get_market_snapshot` amount path remains independently paced.

The source provides neither a source timestamp nor source-record-count semantics.
Both remain absent; local `observed_at` is never copied into `source_at`, and a
poll sequence is never called source completeness. The exact snapshot
`LastClose`, `Open`, `Max` and `Min` values are independently admitted as
observation-time CNY/share fields after bounded schema, unit and serial-live
validation; none is relabelled as the current-price family. Strict source
freshness and source-record count remain unavailable.

Price, cumulative-amount and cumulative-volume anomaly triggers are admitted
only when the monitor receives an explicit positive, versioned rule
configuration. The repository supplies no threshold, window, hysteresis or
cooldown default. Triggered and rearmed messages must carry a deserializable Core
`AnomalyEvent` binding the exact rule identity, endpoint evidence, input digest,
instrument and stream cursor. Warm-up, cooling and reset updates remain
unadmitted status messages. Calendar-date, session, midday, rollback, gap and
terminal-generation transitions reset affected state; unknown source continuity
remains explicit. The Agent and gRPC server independently deserialize and verify
every admitted event and reject marker-only promotion.

## BR-049 Transport and normalized-contract hardening

TDX compressed responses must be rejected before unbounded allocation, must not
exceed the repository ceiling, and, when the wire header declares an
uncompressed size, must decode to that exact size. Async connect, read, write and
response waits are bounded; the connection-pool mutex is never held while
waiting for a response. A transport failure may rebuild the configured pool,
but it may not reorder historical bars or bypass board-code preflight checks.

The local-terminal Agent reconnects only transient gRPC and command-stream
failures. Malformed or contradictory monitor frames and monitor-output closure
restart the monitor with a new generation after the configured delay. Permanent
authentication/configuration failures, server stop instructions and sequence
contradictions remain explicit terminal failures rather than retry loops.

TDX financial archives use the bounded report protocol and never fall back to
unauthenticated HTTP.

Normalized option records are constructor-sealed. Routable records expose their
actual source and observation evidence plus any record status. Router selection
rejects `Stale`, `Conflicted` and `Unsupported` records, and an explicit strict
policy may additionally require `Available`. Provenance always contains a
non-empty batch ID; malformed serialized evidence is rejected before routing.
An eight-digit calendar date is never accepted as epoch seconds.

An active TDX Agent sends bounded idle heartbeats. The server expires a stream
that sends neither an event nor a heartbeat within its configured deadline and
removes the command channel before reporting it connected. Eastmoney public and
authenticated diagnostic calls share one production pacing lane. None of these
hardening changes promotes a Provider, data family or diagnostic admission.

## BR-050 Derived market-data product boundary

`IndexQuotes`, `IntradayShape`, `T0Evidence`, `OutcomeDailyBars`, and
`UpperLimitPoolReview` are versioned external data products, not aliases that
permit an arbitrary existing Provider response to be relabelled. Their JSON
contracts are fixed by `docs/integrations/grpc-derived-products.md`: four remain
v1, while `T0Evidence` is v2 and requires the caller's exact offset-bearing
`requested_at`. Every
request is explicitly bounded and every output retains the exact normalized
Provider input evidence. Nullable source fields remain null; zero, local fetch
time and another family's evidence must not fill a missing value.

`IndexQuotes` accepts only exact index identities and requires source-backed
freshness. `IntradayShape` consumes one complete, ordered minute series and uses
only its documented deterministic arithmetic. `T0Evidence` and
`OutcomeDailyBars` are TDX-only atomic compositions with no routing, fallback or
mixed-Provider success. `UpperLimitPoolReview` requires all four exact pool
families for one trading date and may expose facts and counts but no trading
recommendation or strategy score.

The five RPCs are append-only. A product remains false and returns typed
`UNIMPLEMENTED` before Provider I/O until its complete composition,
deterministic contract suite and live admission are registered. `IndexQuotes`,
`IntradayShape`, `T0Evidence`, `OutcomeDailyBars`, and `UpperLimitPoolReview` meet that gate
through bounded deterministic compositions and two live plus three serial
observations. `T0Evidence` binds one Quote, one five-level book, the requested
daily bars and requested five-minute bars from TDX for every exact instrument.
It echoes the caller's original `requested_at` into every record and commits it
to the v2 digest; server current time cannot replace that capture boundary.
Its response `observed_at` is the current local Asia/Shanghai observation time;
the four original evidence objects remain unchanged, and the response
`source_at` stays absent unless all four source instants are present and equal.
It is an evidence bundle, not a BR-033 realtime freshness claim. Adding an
ordinary empty record, fixture result, partial bundle or client-selected
`allow_unadmitted` path does not satisfy production admission.

## BR-051 CFFEX fixed schedule and plaintext notice diagnostic boundary

The production `FuturesDeliveryCalendar` is a versioned checked-in 2026 planned schedule
for IF/IH/IC/IM only. It performs no runtime network I/O, returns exact monthly
delivery/last-trading dates with `Cash` settlement, and rejects every non-2026
request before I/O. A new year requires a new reviewed revision and tests; the
runtime never extends dates by a calendar formula. The revision is grounded in
the official [equity-index futures contract rule](https://www.cffex.com.cn/hs300/)
and [2026 holiday closure notice](https://www.cffex.com.cn/jystz/20251217/46425.html).
The public gRPC contract is schema v2: `schedule_status=Planned`, product-specific
`rule_url`, and an official `holiday_calendar_url`. The legacy `notice_url`
is not projected to clients: no monthly notice or completed settlement is
claimed. Static plans are conditional on no extraordinary non-trading or later
exchange adjustment; confirmed-event reminders must fail closed until separate
month-specific confirmation exists. Version 1 public requests are rejected.

The separate explicit diagnostic may read only the
public, credential-free HTTP origin `http://www.cffex.com.cn` and only the exact
bounded paths `/cn/jystz.html`, `/cn/jystz_<2..=120>.html`, and
`/cn/jystz/<YYYYMMDD>/<numeric-id>.html`. It sends GET only, no body, cookies,
authorization, proxy override, redirect, query or fragment; it applies the
existing positive timeout, 8 MiB response limit and shared minimum one-second
request-start interval.

Every successful diagnostic preserves `plaintext_http` as acquisition evidence
in its deterministic batch identity and blocker. The record's `notice_url` is
the same host/path normalized to the official HTTPS canonical reference only;
it is not evidence that HTTPS was used to fetch the document. The complete list
and detail still pass the existing title, publication date, contract-month,
four-product, delivery-date and settlement-price wording checks. Missing or
changed fields fail the atomic diagnostic. The response remains incomplete and
`UNADMITTED`; browser reachability, one successful notice or canonical HTTPS
normalization cannot promote production admission.

## BR-052 Baidu source technical-bar boundary

The admitted Baidu `TechnicalBars` family is limited to one validated A-share
equity, daily interval, at most 2,001 source rows, unadjusted OHLCV/amount and
optional source-supplied MA5/MA10/MA20. Missing source MA values remain absent;
they are never locally recomputed or filled with zero. Every record preserves
its source date, Baidu identity, local observation time and atomic batch ID.
Admission does not claim a complete trading calendar, adjusted-price
continuity, a corporate-action explanation or a generic Baidu
`HistoricalBars` route. Those are separate capabilities and remain false.

## BR-053 Local observation-time boundary

When a Provider does not publish one trustworthy source instant, an explicitly
registered observation-time contract may use the current local Asia/Shanghai
clock as `observed_at`. It must preserve every available record `source_at`,
leave a missing or non-common batch `source_at` absent, retain the exact input
evidence and state that the result is ineligible for BR-033 strict source-time
freshness. Local time never repairs wrong identity, missing required fields,
partial coverage, unordered data, stale source dates or licensed-data gaps.

## BR-054 gRPC news record evidence and caller cutoff

`GlobalNews` schema version 2 returns every record's complete original
`SourceEvidence`. Record provider, batch ID and observation time must agree with
the selected Provider and response batch; record `source_at` must identify the
same instant as normalized `published_at`, must not exceed `observed_at`, and
must remain in its original Provider format. Records are strictly newest first,
and response `source_at` is exactly the newest record's source string. A batch
source time is never used to construct an older record's evidence. Any missing,
mixed, conflicting, future, unordered or substituted record evidence rejects
the entire batch as non-retryable `invalid_evidence`.

`InstrumentNews` schema version 2 additionally requires the caller's exact,
unambiguous `captured_through` instant. The service may use its China calendar
date as the Provider's inclusive end date but must exclude records later than
the exact cutoff after validating complete Provider pages. It never replaces
the cutoff with the server's current date or observation time. A complete,
fully evidenced Provider batch that retains no record at or before the cutoff
is an admitted verified-empty response: records are empty, batch `source_at` is
absent, and the real upstream batch ID and observation time remain intact.
This boundary also applies to the bounded Eastmoney ranking response, Miaoxiang
auction/breadth responses and fixed CFFEX schedule: local time is observation
evidence only. It does not promote complete multi-page rankings, complete
Level-2 auctions, CFETS DR007 or IMF data.

`GlobalNews` accepts the same caller cutoff as a request-level extension in
schema version 3: when `captured_through` is present the response excludes every
record published later than the exact instant after validating the complete
Provider pages, a complete fully evidenced batch that retains no record at or
before the cutoff is the same admitted verified-empty response (records empty,
response `source_at` absent, upstream batch ID and observation time intact), and
version 2 requests continue to be accepted unchanged. Record and evidence
schemas remain version 2: the extension changes neither.

## BR-055 EMQuant completed daily-bar admission

The production EMQuant `HistoricalBars` scope is limited to Shanghai and
Shenzhen equities, `interval=Day`, an explicit inclusive start/end range and at
most 800 returned unadjusted `csd` rows. Every row requires source OHLC, volume,
amount, a calendar-valid source date, Eastmoney provider identity, local
observation time and the shared non-empty batch identity. The complete source
response is validated in strictly increasing date order before caller-limit
projection. An omitted range, intraday/weekly/monthly/yearly interval, Beijing
or non-equity identity, missing current-day field, malformed row, partial
response or oversized bridge output fails before a production result.

Repository admission and runtime entitlement remain independent. Missing SDK
runtime state is advertised as runtime-unavailable. Expired or insufficient
account entitlement is a typed Provider failure with no records; it is never a
verified-empty market batch and no zero, previous-day value or alternate
Provider fills it. Quote, order-book, minute-bar and money-flow EMQuant families
remain unadmitted until their own complete field contracts pass bounded live
and serial-load evidence.

## BR-056 Official HITHINK Fuyao admission

The official HITHINK Fuyao Provider uses only `https://fuyao.aicubes.cn`, the
`X-api-key` header and the exact versioned GET paths registered by Gate A. The
API key is process configuration: it must not enter requests, logs, evidence,
fixtures or commits. One clone-shared gate spaces request starts by at least
500 milliseconds. Redirects, proxies, compressed response bodies, unknown
paths/query keys, non-JSON responses and bodies over four MiB fail closed.

Production `HistoricalBars` accepts one six-digit Shanghai, Shenzhen or Beijing
equity, one standard `.SH`/`.SZ` index, or one Shanghai/Shenzhen exchange-traded
fund. All require `Day` and an explicit inclusive range; equities and indices
are bounded to ten years and ETFs to five. Equity requests always send
`adjust=none`; index and ETF paths send no adjustment parameter. The complete
bounded response is validated before the most recent caller limit is applied.
The response `thscode`, `interval` and asset-specific `adjust` state must echo
the request, bar dates must be unique Shanghai-midnight dates inside the range,
the response timestamp must identify the latest returned bar, volume converts
source shares to Core lots by dividing by 100, and amount stays in source
currency units. No completed row may be filled or inferred.

Actual local HistoricalBars caller-limit deletion creates a nonempty quality
issue and `complete=false`; no deletion retains the existing strict quality.
The independent gRPC canonical version-2 observation envelope binds original
request bytes and preserves validated row counts, actual truncation, response
body hash/length/final URL, and only native fields actually returned. Optional
native adjustment omission and null are distinct. Source exhaustion, authority
calendar coverage and missing-date reasons remain Unknown; revision and
historical publication time remain NotProvided; PIT is not certified. A true
validation/quality flag or an empty source row set cannot promote these claims.

Production `MarketStatistics` accepts one through 100 unique A-share equities
and requires exactly one response row in request order. It maps only `pe_ttm`,
`pe_mrq` and `pb_mrq`; `null` and negative values are preserved. The batch
timestamp is the newest valid time among the response metrics and must not be
copied into record evidence as though all metrics shared that instant. Source
`ps_ttm` and `pcf_ttm` are validated but remain absent from the frozen Core v1
record until a versioned contract adds them.

Production `LimitPools` supports only explicit-date `Upper`, `Lower` and
`Broken`. Every declared page is fetched and checked for stable timestamp,
total, page count, page size and unique instrument identity before a caller
limit is applied. Empty non-trading dates remain truthful empty batches.
`PreviousUpper` is unsupported because Fuyao exposes no exact equivalent.
Production `Popularity` maps the official 24-hour hot-stock response and keeps
identity, unique rank, heat, rank change and response source time. The live API
currently emits `heat` as either a JSON number or a strict finite numeric
string; no other string coercion is allowed.

Production `FinancialStatements` accepts one through eight unique A-share
equities and one of `Income`, `Balance` or `CashFlow`. It requests the most
recent twenty quarterly consolidated periods per instrument. Every documented
line is retained, including explicit `null`; `period_end_ms` becomes the report
period and `report_date_ms` becomes both `announced_on` and that record's raw
`unix-ms:` source evidence. The response `timestamp` must equal its latest
`period_end_ms`; it is not a publication timestamp. Batch `source_at` is the
latest record publication time and must not be copied over older records.

Production `CorporateActions` accepts one A-share equity and an optional exact
inclusive range whose end is not later than the current Shanghai date. It maps
only source-published positive cash-per-share and
bonus-per-share terms as implemented distribution events on the exact ex-date.
The endpoint publishes no batch source timestamp, so response and record
evidence keep `source_at` absent; local observation time never fills it. A
negative term, an all-zero event, duplicate ex-date, identity conflict or event
outside coverage rejects the whole response.

Production `SecurityMetadata` accepts one through 32 unique A-share equities,
standard exchange indices or exchange-traded funds. Exact `thscode`, exchange,
asset type, name and currency are validated. Documented nullable native
`list_date`, `end_date`, `last_trade_date` and `last_delivery_date` fields are
accepted and validated as canonical dates before exact-identity filtering;
omission remains an explicit backward-compatibility policy. They are private
source fields, not exported Core listing/lifecycle evidence. Contract expiry
is not equity delisting, and the current code-table loading time is not
historical fact availability. Board, ST state, Core `listed_on` and price-limit
rules stay absent, and each record has `DataStatus::Unavailable` even though
the returned identity batch is complete. Standard indices may expose a
provider-native ticker such as
`1B0300`; only exact `thscode` is mapped to the Core identity and the auxiliary
ticker is validated but not rewritten into the record.

Production `RealtimeQuotes` accepts one through 60 unique A-share equities and
requires exactly one response row in request order. It preserves price,
previous close, open, high, low, percentage change, turnover and source volume
converted from shares to Core lots. The endpoint publishes no name or
provider-issued timestamp for each row, so every record explicitly keeps
`source_at=null` and `DataStatus::Unavailable`; local observation time never
fills the missing source time. A positive optional response `data.timestamp`
is batch-only provenance and must never be copied into record evidence.

The auction response has no exact trading date, directional unmatched bid/ask
quantities or record source time. Auctions are available only through the
provider-specific
`magic.market.hithink_current_auctions.request` diagnostic: it fixes
`stage=final`, validates the complete response, converts source lots to shares,
uses the response assembly timestamp only as `observed_at`, and leaves
`source_at` and both directional queues absent. It remains repository-unadmitted
and cannot satisfy or be substituted for an exact-date auction request. Key
absence, expiry, authentication/permission denial, rate limiting, upstream
unavailability, query rejection and invalid provider responses are distinct
typed terminal outcomes. None may return records, synthesize timestamps, or
fall through inside the selected `HithinkFinance` request.

Fuyao's separate auction benchmark may return a resolved query `date`, and its
calendar returns trading days. Neither contract binds its date to an auction
snapshot record or batch. A benchmark/calendar date must not be joined to the
snapshot as `trading_date` or `source_at`; an operation-level alternative must
retain its own Provider identity and requires a separate caller-selected request.

## BR-057 Runtime observability boundary

Production stderr records carry a UTC RFC3339 timestamp, severity, stable
low-cardinality target and event identity. Authorization metadata, credentials,
complete payloads and unrestricted upstream text never enter logs. Operational
timestamps and process clocks are telemetry only and must never become Provider
`source_at`, record `observed_at`, batch evidence or an admission witness.

Unary query telemetry is recorded once at the gRPC query seam as bounded
process-lifetime aggregate counters and durations with no Provider, instrument,
request-ID or payload labels. Successful queries do not emit per-request logs. A
query that fails closed at the seam emits exactly one bounded server-side record
carrying the request ID, the operation and the reason code, and never the failure
message: an arm whose caller-visible message is scrubbed or Provider-derived must
stay diagnosable without copying that text into the log. A failure the caller owns
and can already read verbatim is not such a record.
The implementation uses only a monotonic clock and relaxed atomics on the query
path; cancellation releases the in-flight gauge. Event telemetry reuses the
existing `EventHub` state lock and adds no lock, exporter, listener, queue or
background task. Health and listener-status responses expose snapshots only
when explicitly requested. Telemetry failure or absence cannot change market
data, completeness, routing, retry classification or fail-closed behavior.

## BR-058 Sina call-auction no-trade order-book admission

A Sina snapshot current-price value of zero during call auction means that no
trade price exists yet; it is not a protocol failure and must not invalidate
the independently sourced five-level order book in the same packet. A complete
book with source time remains available even when the last-traded price is
absent. The quote path must not substitute previous close, best bid, best ask,
zero, observation time or any derived value for the missing trade price.

Consumers needing auction queue liquidity use the existing `OrderBooks`
operation. Sina remains unsupported for the complete `Auctions` capability:
five-level queues do not prove matched price, matched quantity, directional
unmatched totals, auction phase or a Level-2 auction contract.

## BR-059 Limit-pool route and local-terminal supervision

An unpinned `LimitPools` query tries the registered production Providers in their
deterministic registration order. The exact request is unchanged on every
attempt. A successful complete batch, including a truthful verified-empty batch,
terminates the route immediately and is the only outcome that returns data.

Three outcomes advance to the next candidate instead of terminating, because
each is a fact about that candidate rather than about the request:

- A batch whose own quality state reports it incomplete. The registered
  completeness rules sanction a truncated best-effort batch as an explicit
  quality state, so a candidate that cannot prove the pool is whole is recorded
  as a bounded `rejected`/`response_invalid` attempt and the route continues.
- A scope the candidate does not serve. The registered scopes of the production
  candidates differ, so a candidate that declines one pool family must not deny
  the caller the candidates that serve it; it is recorded as a bounded
  `rejected`/`unsupported` attempt and the route continues.
- A date the candidate's own source has not published. A source that publishes
  only its current trading date cannot attest another date, which is a
  limitation of that source rather than a defect in the request, so it is
  recorded as a bounded `rejected`/`source_precondition` attempt and the route
  continues. The candidate's own date guard is unchanged: it still refuses a
  date whose evidence it cannot prove. This is deliberately not counted as a
  scope decline, because a date **no** candidate can attest is an exhausted
  route over candidates that do serve the operation, and the caller keeps the
  bounded attempt trace of every candidate tried.

Every other non-retryable failure still stops the route: invalid requests,
authentication and permission failures, response/evidence conflicts and
transport or protocol faults. A scope that every candidate declines stays that
unchanged unsupported-scope error. A date that every candidate declines stays a
non-retryable failure, reported as the exhausted route above rather than as a
stopped one. Retryable availability, timeout and rate-limit failures advance as
before. An explicit `preferred_provider` never falls through.

An exhausted route reports one bounded attempt per candidate it tried. An
exhausted or stopped route returns only bounded safe typed Provider attempts; it
never returns stale records, mixed provenance or partial success.

## BR-060 HITHINK current auction observation

`CurrentAuctionObservations` is a narrow production contract distinct from the
complete `Auctions` capability. It accepts 1 through 100 unique A-share
instruments and a required upstream stage of `live` or `final`. Every successful
response must contain exactly one row per requested instrument in request order
with matching `thscode` and ticker identity.

The record preserves all documented Fuyao snapshot numeric values. Source
`auction_volume` is converted from lots to explicitly named shares. The signed
`auction_unmatched` value remains provider-native because Fuyao publishes no
unit or sign-to-bid/ask mapping. It must never be copied into either directional
queue. Zero auction/open/last price means no price is available and becomes
`null`; zero volume and amount remain legitimate zero observations.

Fuyao `data.timestamp` is response assembly time and may be used only as record
and batch `observed_at`. The contract has no `trading_date`; record and batch
`source_at` remain absent. A calendar date, benchmark date, local date, current
time or another Provider must not fill those fields. Consequently this operation
cannot satisfy BR-033 freshness, an exact-date auction request, or the complete
Level-2 contract in BR-035. Unknown fields, invalid numbers, identity/cardinality
conflicts, response/request-stage conflicts and `not_ready` fail the whole batch
without partial records.

Fuyao reports `auction_phase=matched` with `data_status=final` between the 09:25
matching result and the later `closed` terminal state; both `matched` and
`closed` are admissible final phases. A `final` snapshot with `matching` remains
self-contradictory and fails the whole batch.

## BR-061 Jin10 rolling economic release observation

`EconomicReleaseObservations` exposes only public, unlocked type-1 structured
release rows found in Jin10's current bounded mixed flash window. It accepts a
maximum of 20 returned rows and an optional exact source country. It is distinct
from `EconomicCalendar`: it has no date range and makes no claim that all events
for a day, country or future schedule are present. `EconomicCalendar` remains
repository-unadmitted.

Every non-empty record preserves the source event and indicator identities,
country, name, period, scheduled time, observed release time,
previous/consensus/actual/revised values, unit, importance and impact. Numeric
zero is data, not absence. Normalized `scheduled_at` and `released_at` are
RFC3339 instants; evidence `source_at` preserves the original source row time
and denotes the same instant as `released_at`. `observed_at` is local receipt
time and must not fill either source field.

A fully validated public flash window with no eligible type-1 row is a complete
zero-record result with no batch `source_at`. This proves only that the fetched
rolling window contained no release observation. Malformed eligible rows,
duplicates, evidence conflicts, invalid times, source time after observation,
oversized windows and incomplete quality reject the whole batch. Ordinary news
text is never parsed to invent calendar events or values.

Repeated transient TQ loopback failures for the same discovered terminal
candidate retain one pending monitor generation. Losing a previously running
loopback advances continuity once; retrying the unchanged pending candidate does
not create an Agent reconnect storm. Terminal absence, replacement, conflicting
identity or permanent schema failure still clears the pending identity and
preserves the existing fail-closed reset semantics.

The production Agent argument file uses `restart_budget=4294967295` as the
explicit unbounded-retry sentinel. This keeps one monitor process alive while an
unchanged terminal is absent or its loopback is temporarily unavailable, so the
Agent connection and pending generation are not replaced every few minutes.
Finite diagnostic and acceptance runs continue to use a finite restart budget.

An optional current-user deployment watchdog may restart only the exact
registered `TdxW.exe` path whose SHA-256 matches the checked-in compatibility
identity. It never kills a terminal, starts a second ambiguous candidate,
automates login, changes TQ configuration or treats process existence as data
readiness. Process identity and fixed-port `127.0.0.1:17709` readiness are logged
as separate low-cardinality states and do not change any data admission.

## BR-062 FRED date-only economic release schedule

`EconomicReleaseSchedule` exposes only release dates published through FRED's
official `releases/dates` interface. A request carries an inclusive date range
of at most 366 days and a maximum of 100 returned records. The Provider must
acquire and validate every declared source page before applying the caller
limit; more than ten 1000-row pages, changing counts, missing offsets, duplicate
identities, reversed dates or out-of-range rows reject the whole batch.

Each record preserves the positive FRED release ID, non-empty release name,
exact `release_date` and optional original `release_last_updated`. A calendar
date and a metadata update label are not release instants. Record and batch
`source_at` therefore remain absent; `observed_at`, midnight, current time,
news publication time and values from another Provider must never fill them.
FRED's date ordering is validated before same-date rows are deterministically
ordered by release ID. A complete zero-record response proves only the exact
queried FRED date range. It does not prove a complete global economic calendar.

## BR-063 Concurrent realtime-quote route

An unpinned `RealtimeQuotes` request races every repository-admitted,
runtime-available Provider registered for that operation with the exact same
immutable request. The first successful result containing at least one
normalized record wins, even when record-level evidence makes the result
incomplete or unavailable for strict freshness. Records from different
Providers are never merged, relabeled or used to fill one another's missing
fields. The winning `QueryResult.provider` and every record's Provider evidence
identify the actual selected source.

Each Provider permits at most one detached unpinned quote attempt at a time, so
a timed-out or slow loser cannot create an unbounded worker backlog. A busy
Provider contributes the safe retryable `provider_busy` attempt. Empty results
and typed errors cannot win; a Provider-local `InvalidRequest` cannot abort a
race while another Provider may still satisfy the same public request. After
all candidates finish or are busy, the service returns a deterministic
registration-order `ProviderRouteFailure`; when every candidate rejects the
public request as `InvalidRequest`, the original request classification is
preserved.
An explicit `preferred_provider` remains pinned to that one Provider and never
races or falls through.

## BR-064 Financial statement fiscal-period evidence

`FinancialStatements` schema version 2 preserves a Provider's exact
`fiscal_period` label in each record. Hithink Fuyao values such as `Q1`, `H1`,
`Q3` and `FY` are retained as source text; they are not reconstructed from
`report_period`, the current date or another Provider. Providers that do not
publish a proved label return `null`.

Version 1 remains accepted and its record projection omits `fiscal_period`.
Clients that require period identity must explicitly send the existing request
schema with `schema_version=2` and must reject or skip a missing label. A label
does not alone prove cumulative-versus-single-quarter numeric semantics. Only a
same-issuer, same-fiscal-year `FY` actual may be compared with a full-year
consensus estimate without an additional period-basis contract.

## BR-065 Provider attempt trace is closed and atomic

External gRPC `provider_attempts` is a bounded, one-based, contiguous trace.
The only valid outcomes, reason codes and boolean combinations are those
published in `grpc-external-api.md`; Provider identity must match the exact
case-sensitive identity advertised by the same endpoint's capability snapshot.

A trace contains at most 16 entries. The server must reject an internal route
trace of 17 or more entries as a safe `INTERNAL` error with no partial attempt
array; it must never truncate a longer trace into an apparently complete one.
Unknown values, gaps, duplicate ordinals or illegal retryable/terminal
combinations are not eligible for client control decisions.

## BR-075 Terminal watchlist mirror is opt-in and atomic

When `MAGIC_TDX_WATCHLIST_HOME` is set, every validated `SetWatchlist` call mirrors the same
list to `<home>/T0002/blocknew/zxg.blk` before the Agent command; when it is unset the call
touches no file. `EQUITY:SH` maps to `1<code>` and `EQUITY:SZ` to `0<code>`; `EQUITY:BJ` has no
proven block-file market prefix and rejects the whole call with `FAILED_PRECONDITION` without
advancing the revision or sending the command. The file is replaced atomically after a
timestamped backup under `blocknew/watchlist-backups` (same-directory temporary file, `fsync`,
rename), ASCII with CRLF, and contains exactly the monitor list: entries the monitor list cannot
express, such as the `1999999` index entry, are removed. `zxgmore.dat`, `blocknew.cfg` and
`gs_bak/` are never written. Non-ASCII content or an unrecognized existing line rejects the
call. A successful response still means only that the command was queued and the file replaced:
the client must be fully restarted to reload the block file; Ctrl+R does not reload it, and the
client rebuilds `zxgmore.dat` on restart. List length remains bounded by the Agent-advertised
maximum.

## BR-066 Bounded content discovery and semantic-channel admission

An unpinned `GlobalNews` production query prefers the explicitly configured
`WallstreetCn` handler rather than registration order. An explicitly selected
Provider remains pinned. This preference does not silently merge, retry or
substitute source records after a selected Provider fails.

iWencai `SemanticSearch` repository admission covers the exact `Report` channel
only. `News`, `Announcement` and `General` return typed `Unsupported` before
transport even when a runtime API key is present. A diagnostic response cannot
promote a channel, and unsafe source URLs cannot be rewritten or omitted from an
otherwise strict Provider batch.

Composition-level content discovery may select candidates only from the
already admitted, bounded source windows. A news query inspects at most 20
records per admitted Provider and reports every attempted Provider's success or
failure; a failed source is never represented as zero matching news. A Cninfo
disclosure query inspects at most 300 records for one market day or 200 records
for one issuer's explicit date range. Title-derived labels remain discovery
candidates, not verified company events, amounts, dates or source categories.
Original canonical payloads and source evidence are retained; cross-Provider
records are not wrapped into one fabricated atomic `DataBatch`. No result from
these bounded windows claims complete historical or full-market coverage.

## BR-067 Official publication evidence and disclosure candidates

The native domestic-publication client has a closed publisher/channel catalog
with independent BR-009 admission for each source. Formal listing and original
methods reject unadmitted sources before I/O. Probe methods cannot elevate
admission. Only the verified current source page and exact same-host original
HTML paths are eligible; every source row is validated before caller limit.
Canonical URLs, exact source date labels and precision, actual response URL,
observation time and response-byte SHA-256 remain evidence. Date-only labels
never become midnight instants, and page generation time never substitutes for
publication time. Ambiguous publication metadata is an explicit failure.
Separate listing and article requests are not a single atomic source snapshot.

The native `publication_label_origin` distinguishes HTML listing rows, list API
fields, original metadata and visible original date/time lines. The exact
source-specific visible labels are authoritative for MOF, CSRC, MIIT and NEA;
their missing or ambiguous labels fail without a metadata fallback. MOF, CSRC
and NEA originals retain date precision, while MIIT retains the visible minute
precision. Conflicting page metadata does not supply a publication instant.
MOF admission covers the comprehensive department's policy-release column;
MIIT covers ministry leadership activities; NEA covers the news-center's two
verified five-row bureau-work windows. These bounded scopes do not admit the
previous mixed-HTTP or empty dynamic source columns.

Bounded Cninfo discovery supports fourteen title-derived disclosure candidates:
annual and half-year reports, earnings forecasts, shareholder reductions,
repurchased-share reductions, shareholder increases, equity issuance, control
changes, share transfers, pledges/releases, freezes/releases, share repurchases,
equity incentives and employee ownership. Mixed or unsupported titles remain
unclassified. A plan, approval or implementation title preserves its original
wording and is never promoted to a completed event, ownership amount, stake
percentage, effective date or control graph. Current source windows do not
prove exhaustive history or full-market coverage.

## BR-068 Official publication service and collection journal

`OfficialPublications` and `OfficialPublication` expose BR-067 native evidence
as one versioned canonical envelope per source response. The exact selected
publisher is retained, `source_at` stays absent without proven time-zone
evidence, and bounded-response completeness never claims complete history.
Service operations share a source client's limiter and cannot widen its
15-second HTTP timeout. Gacc has no formal or diagnostic service handler.

The opt-in periodic collector uses these registered operations serially, with
positive bounded limits and a delay after each completed round. Each successful
response and each failed query is recorded separately in an append-only journal;
a failed original never erases its successful listing or becomes an empty
success. Observations are not deduplicated into a fabricated atomic snapshot.
Collection file errors fail explicitly; no provider SDK owns persistence or
installs a background scheduler.

## BR-069 Cailianpress source-structured news fields

The `Cailianpress` news registration (with the append-only legacy selector
`Cls`) may expose item ID, title, the source's own brief, the source body text
(which may echo the brief), source-declared securities from `stock_list`,
source-declared subjects and tags, publisher, publication time, canonical HTTPS
link, language and per-record `SourceEvidence`. This is source-structured
metadata: security identity comes from the source's explicit fields, never from
text inference, and every listed identity must pass the normalized
`sh`/`sz`/`bj`-prefix or exact-uppercase `.BJ` rules before it enters a record.
Malformed, unsupported or depositary-receipt ranges are typed `Protocol` errors
that fail the whole batch; they are never silently dropped. The registration
reads only the public roll endpoint, fetches no article pages, keeps no storage,
cache or search index, and `instrument_news` remains typed `Unsupported`. Both
selectors carry `ProviderId::Cailianpress` evidence and share the crate's serial
request gate (one-second minimum spacing, concurrency one, at most 50 records
per request). Admission evidence: two bounded live probes plus a serial load
probe; the public-web endpoint grants no SLA or redistribution license.

## BR-070 SSE trading calendar checked-in revision boundary

The `TradingCalendar` operation is a versioned checked-in 2026 Shanghai
trading-day vector (242 dates) derived from the SSE annual closure notice
(上证公告〔2025〕45号, published 2025-12-22) and the State Council holiday
arrangement. It performs no runtime network I/O, rejects every other year and
venue before any work, and the runtime never extends dates by a calendar
formula; a new year requires a new reviewed revision and tests. Because the
exchanges publish closure arrangements rather than a machine-readable
trading-day list, the vector is a derived, reviewed revision: the operation
description, the contract document and the admission registry all state this
boundary. The family's `evidence.source_at` is the notice's own publication
moment (forward-looking semantics: every future date holds at publication
time) and must not be consumed as a per-record observation time, nor joined to
other families to fabricate source times. The calendar answers only "is the
exchange open on this date": it carries no per-security suspension state, no
intraday unscheduled-closure adjustments, and no cross-venue differences;
SSE venue only, Shenzhen applicability is not established.

## BR-071 Qualified trading facts provider-observed boundary

The `QualifiedTradingFacts` operation returns provider-observed facts only
(`quality=provider_observed`); it never emits `authoritative`. Lifecycle fields
(`listed_on`, `listing_state`) come from TDX security metadata and are limited to
`listed` / `not_yet_listed` / `unknown`; `delisted` is never emitted because no
delisting source exists, and `listed` must not be consumed as proof that a
security is trading. The price band (`limit_up`/`limit_down`) is served only from
the Tencent market-statistics source values for the observation snapshot day
(the Shanghai calendar date of that batch's `source_at`); historical dates stay
`null`, `price_band_source` is non-null only when a band value was actually
supplied, and no band may be derived from a previous close or a code rule. There
is no suspension source: an explicit `suspension` subset request is a typed
`Unsupported` (gRPC `UNIMPLEMENTED`, `reason_code=capability_unadmitted`), never
an empty array and never `false`. Requests are bounded to 50 unique A-share
equity instruments, 250 unique dates restricted to the checked-in SSE 2026
trading-day revision, and at most 500 instrument-date rows; any provider batch
failure or omitted instrument fails the whole call closed, and `complete=true`
only states that every requested row was produced under these bounds.

## BR-072 Local-terminal trading-status observation boundary

The optional local-terminal monitor may publish a bounded trading-status
observation (`magic.market.monitor.trading_status`) for watchlist equities,
derived only from the vendor `get_more_info` fields `TPFlag`,
`StopJYDate_Recent` and `HqDate`. `suspended` is `true` only when `TPFlag` is
exactly `"1"` and `false` only when it is exactly `"0"`; any other value, a
missing field, a non-zero `ErrorId`, or an unavailable terminal suppresses the
event rather than inferring "not suspended". The status date is the vendor
`HqDate`, not the local calendar date and not a provider source timestamp; the
event carries the local observation time only. The family delivers the current
observation only: no historical suspension, no per-date reconstruction, no
storage, cache or index, and it must never be joined to another family to
fabricate suspension history. The family is false by default
(`LOCAL_TERMINAL_SUSPENSION_ADMITTED`) until a bounded live sample of an
actually suspended instrument proves the field semantics; before that, events
may be emitted only with `status_admitted=false` for diagnostics. Provider
identity is `LocalTerminal`; the path must not impersonate `Tdx`, must not read
account, cash, position, order or execution methods, and remains subject to
BR-043's closed allowlist and loopback-only transport.

## BR-073 Eastmoney board membership identity boundary

`BoardMemberships` may select the `Eastmoney` provider only through an explicit
`preferred_provider=Eastmoney`; an empty preference keeps the TDX route. The
provider reads one Eastmoney stock-page record per instrument and serves the
exact source names: `f127` as Industry, each comma-separated `f129` entry as
Concept, and `f128` as Region. Identities are `eastmoney:industry:<name>`,
`eastmoney:concept:<name>` and `eastmoney:region:<name>`; bare board codes, BK
codes, index identities and Unknown categories are rejected. A placeholder (`-`
or empty) is not a membership, and a stock page with no membership at all fails
the whole request. Requests are bounded to 1..=50 unique Shanghai or Shenzhen
equity instruments; Beijing secid routing is not verified and is explicitly
unsupported. All records carry `ProviderId::Eastmoney`, the same local observed
time and an `eastmoney:board-memberships:<observed-time>` batch identity; the
stock-page record carries no single atomic source instant, so `source_at`
remains absent. The family adds no board codes, no constituent list and no
historical membership. Joining with `BoardFlows` is by exact `board_name`
within the same provider, never by fuzzy matching.

## BR-074 No-last-price instrument list is scoped to the reporting arm

A single-Provider failure populates `ErrorDetail.instruments` (`market.proto`
field 12) only when `reason_code=no_last_traded_price`. It carries that
Provider's distinct requested codes, in request order and without an exchange
suffix. The gRPC message keeps the pre-field text byte for byte
(`no last-traded price for one or more instruments: N instrument(s): a,b`)
because message and field are generated from the same list.

A multi-Provider route reports each arm separately: `ErrorDetail.instruments`
is always empty, and `ProviderAttemptDetail.instruments` (`market.proto` field
7) carries that attempt's own codes, non-empty only when the attempt's
`reason_code=no_last_traded_price`. Arms are never merged, never represented by
the first or final arm, and the route never promotes one list to the top level,
because the arms can disagree about which instruments have no last price.

Every other failure leaves both lists empty; a batch is never partially
published. Each list is bounded by the request's 1..=60 unique instruments, and
truncation is forbidden: a longer list is a failure, never a shortened field.

## BR-076 Institutional holdings are a quarterly A-share top-ten snapshot

`InstitutionalHoldings` (op 68) returns only quarter-end report dates
(`YYYY-03-31/06-30/09-30/12-31`), one market-wide A-share snapshot per request, and
only rows whose source `HOLDER_RANK` is 1..=10. A-share means SH 600/601/603/605,
STAR 688/689, SZ 000/001/002/003, ChiNext 300/301/302 and BJ 920; B shares
(200/201/900) are excluded because the source's `SHARES_TYPE="A股"` filter leaks
them. Legacy NEEQ `400xxx` A-share and `420xxx` B-share rows also appear in older
periods; they are excluded from the A-share sentinel and from results. A report
period with no disclosed rows returns typed `report_not_published`, never a
successful empty array.

`holder_type` is a server-side classification rule, not a source enum: `social`
matches `HOLDER_TYPE="全国社保基金"` or a holder name containing `社保`;
`basic_pension` requires `HOLDER_TYPE="基本养老基金"`; `pension_product` requires
a holder name containing `养老金产品` (observed source types `其它`,
`其他理财产品`, `企业年金`). Holder names are retained verbatim and are never
merged or fuzzy-normalized. Every record carries
`holder_type_rule_version=holder-type-v1`; changing the classification rule
requires a new version, never a silent reclassification. The PIT identity is
`(instrument, report_date, rank, holder_name)`; `HOLDER_CODE` is null for individual
holders and `MXID` is not a row identity, so neither may replace `rank`.

`update_date` is the company `NOTICE_DATE`; `source_at` is the source
`UPDATE_DATE` at `00:00:00+08:00`; `revision` is
`UPDATE_DATE:shares:raw_sha256[..12]`. Shares are exact source shares, not
lots or ten-thousands; `free_float_ratio` is the source percentage divided by
100 and is null when the source omits it.

A batch is complete only after every code-range page reports
`count == rows <= 2500` and the sum of A-share range rows equals the full-market
count minus the B-share range counts. Any short page, sentinel mismatch, duplicate
key with conflicting values or schema drift fails the whole snapshot; a page or
snapshot is never silently truncated. gRPC pagination uses an opaque cursor bound
to the report date, holder set and batch identity; `complete=true` and
`next_cursor=null` only on the last page. A changed batch identity invalidates the
cursor rather than mixing pages from two snapshots.
