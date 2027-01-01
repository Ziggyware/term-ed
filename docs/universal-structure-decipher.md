# Universal Structure Decipher + Semantic Scroll

Mandate added 2026-12-31 (Michael): AI-chosen scroll endpoints; treat all
data the same and figure out the important character sequences
mathematically; use embeddings in the decipher; highest degree of modern
sparse tensor calculus.

## Decipher
All content treated identically — no file-type or language-specific logic.
Important character sequences discovered mathematically from the data:
delimiter discovery (characters that balance/nest statistically),
repetition/autocorrelation structure, change-point detection on
character-distribution/entropy shifts, minimum-description-length
importance, self-similarity at scale.

## Embeddings layer
Local BGE ONNX embeddings, cached per buffer: semantic change-points
(window-embedding cosine drops), sequence identity across paraphrase via
clustering, anomaly importance, intent matching (next place about the same
thing as where the user last stopped/read), silhouette coloring by
embedding cluster.

## Sparse tensor calculus core
Content as sparse tensors over position x symbol x scale/context modes.
Sparse tensor contractions, CP/Tucker-style low-rank decomposition of the
sparse structure tensor, top-k sparse similarity products, tensor-train /
hierarchical low-rank approximations for multi-scale structure,
streaming/incremental sparse updates. Never densify large structures;
complexity scales with nonzeros, not document size squared.

## Semantic scroll landing
Hard flings do not decay by physics alone: AI chooses the endpoint — the
end/start of a discovered sequence spanning more than ~3 screen heights
(open/close sequences counted by characters, words, or offsets), weighing
fling distance vs structure size, scanning vs traveling, last read
position, diagnostics/search hits in path, semantic boundaries. Decay
curve solved backward from the chosen endpoint; small overshoot-settle.

## Silhouette streaming preview
While content is async-streaming/not yet loaded, show a rough display
instantly: line-shape skeleton bars matching length/indentation, colored
by statistical class and embedding cluster; viewport regions resolve to
real text first, progressive sharpening, no blank flash; minimap is the
same silhouette data at another zoom; semantic preview summaries over
unresolved regions where indexed.

## Delivery
At least 2 items per UE round advance this subsystem until decipher +
embeddings + sparse tensor core + scroll landing + silhouette rendering
are wired end-to-end both surfaces, settings toggles, honest partials in
docs/ultra-modern-editor.md ledger.
