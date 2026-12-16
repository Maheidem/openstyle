import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { ReviewCommentStore } from "./store.mts";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, "../../../..");
const jsonlPath = path.join(repoRoot, ".proto/review-comments.jsonl");
const mdPath = path.join(repoRoot, ".proto/review-comments-open.md");

const store = new ReviewCommentStore(jsonlPath);
const md = store.exportOpenMarkdown();
fs.mkdirSync(path.dirname(mdPath), { recursive: true });
fs.writeFileSync(mdPath, md, "utf8");

console.log(`Exported ${mdPath}`);
console.log(md);
