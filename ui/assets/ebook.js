// EPUB / HTML / Markdown / TXT export for the desktop reader.
// No external libraries and no build step: EPUB is a ZIP container, so this
// file implements the small subset of ZIP (store method + CRC32) needed by
// the EPUB 3.0 spec. Everything runs in the WebView2 page and downloads via
// a Blob, keeping the Rust core platform-independent.
(function (root) {
    "use strict";

    // ------------------------------------------------------------------ CRC32
    const CRC_TABLE = (() => {
        const table = new Uint32Array(256);
        for (let n = 0; n < 256; n += 1) {
            let c = n;
            for (let k = 0; k < 8; k += 1) c = (c & 1) ? (0xEDB88320 ^ (c >>> 1)) : (c >>> 1);
            table[n] = c >>> 0;
        }
        return table;
    })();

    function crc32(bytes) {
        let c = 0xFFFFFFFF;
        for (let i = 0; i < bytes.length; i += 1) c = CRC_TABLE[(c ^ bytes[i]) & 0xFF] ^ (c >>> 8);
        return (c ^ 0xFFFFFFFF) >>> 0;
    }

    // ---------------------------------------------------------------- ZIP writer
    // Local file headers + central directory, all entries STORED (no deflate).
    // DOS timestamps are fixed so the same input always yields the same bytes.
    function zipEntries(entries) {
        const enc = new TextEncoder();
        const chunks = [];
        const central = [];
        let offset = 0;

        const u16 = v => [v & 0xFF, (v >>> 8) & 0xFF];
        const u32 = v => [v & 0xFF, (v >>> 8) & 0xFF, (v >>> 16) & 0xFF, (v >>> 24) & 0xFF];

        for (const entry of entries) {
            const name = enc.encode(entry.name);
            const data = typeof entry.data === "string" ? enc.encode(entry.data) : entry.data;
            const crc = crc32(data);
            const local = [
                ...u32(0x04034B50), ...u16(20), ...u16(0), ...u16(0), ...u16(0), ...u16(0),
                ...u32(crc), ...u32(data.length), ...u32(data.length),
                ...u16(name.length), ...u16(0), ...name
            ];
            chunks.push(new Uint8Array(local), data);
            central.push([
                ...u32(0x02014B50), ...u16(20), ...u16(20), ...u16(0), ...u16(0), ...u16(0), ...u16(0),
                ...u32(crc), ...u32(data.length), ...u32(data.length),
                ...u16(name.length), ...u16(0), ...u16(0), ...u16(0), ...u16(0), ...u32(0), ...u32(offset),
                ...name
            ]);
            offset += local.length + data.length;
        }

        const centralSize = central.reduce((sum, part) => sum + part.length, 0);
        const centralBytes = central.map(part => new Uint8Array(part));
        const end = [
            ...u32(0x06054B50), ...u16(0), ...u16(0), ...u16(entries.length), ...u16(entries.length),
            ...u32(centralSize), ...u32(offset), ...u16(0)
        ];
        return new Blob([...chunks, ...centralBytes, new Uint8Array(end)], { type: "application/epub+zip" });
    }

    // ------------------------------------------------------------------ helpers
    function escapeXml(value) {
        return String(value ?? "").replace(/[<>&"']/g, ch => ({
            "<": "&lt;", ">": "&gt;", "&": "&amp;", '"': "&quot;", "'": "&apos;"
        })[ch]);
    }

    function safeFileName(name) {
        return String(name || "未命名作品").replace(/[\\/:*?"<>|]/g, "_").trim() || "未命名作品";
    }

    // Chapter-title-shaped line. Upstream and TOC often spell the same number
    // differently ("第四章" vs "第4章"); exporters write their own heading, so
    // a leading heading-shaped paragraph is always redundant.
    function looksLikeChapterHeading(text) {
        const line = String(text || "").trim();
        return /^第[0-9零〇一二三四五六七八九十百千两]+[章节回卷篇部集]/.test(line)
            || /^(序章|序言|楔子|引子|番外|尾声|终章|后记|前言)([\s：:·—-]|$)/.test(line);
    }

    function paragraphsOf(chapter) {
        // Idempotent: online chapters arrive pre-normalized, imported local
        // chapters are plain text, but EPUB imports keep their heading as the
        // first line - route everything through the same cleaner.
        const text = toPlainText(chapter.content, chapter.title);
        return text ? text.split("\n") : [];
    }

    function sleep(ms) {
        return new Promise(resolve => setTimeout(resolve, ms));
    }

    /** Upstream chapters arrive as HTML fragments; turn them into clean
     *  paragraphs before any exporter sees them. */
    function toPlainText(content, title) {
        const raw = String(content || "");
        if (!raw) return "";
        const doc = new DOMParser().parseFromString(raw, "text/html");
        function collect(node) {
            if (node.nodeType === Node.TEXT_NODE) return node.textContent;
            if (node.nodeType !== Node.ELEMENT_NODE) return "";
            const tag = node.nodeName.toLowerCase();
            if (["script", "style", "iframe", "object", "embed", "template"].includes(tag)) return "";
            if (tag === "br") return "\n";
            const text = Array.from(node.childNodes, collect).join("");
            return /^(p|div|h[1-6]|li|blockquote|tr)$/.test(tag) ? `\n${text}\n` : text;
        }
        const paragraphs = collect(doc.body)
            .replace(/\r/g, "")
            .split(/\n+/)
            .map(line => line.replace(/[\u200b-\u200d\ufeff]/g, "").replace(/\u00a0/g, " ").trim())
            .filter(Boolean);
        const wanted = String(title || "").replace(/\s+/g, "");
        while (paragraphs.length) {
            const first = paragraphs[0].replace(/\s+/g, "");
            if (!first || !wanted || first !== wanted) break;
            paragraphs.shift();
        }
        // The wording may differ from the TOC ("第四章" vs "第4章"); any
        // heading-shaped opener duplicates the heading the exporter writes.
        if (paragraphs.length && looksLikeChapterHeading(paragraphs[0])) {
            paragraphs.shift();
        }
        return paragraphs.join("\n");
    }

    /** Pull up to 200 chapters per request through the core's bulk full
     *  endpoint. One request replaces hundreds of signed upstream calls, which
     *  is what keeps large books from hitting per-chapter throttling. */
    async function fetchBulkChapters(bookId, chapters, notify) {
        const found = new Map();
        if (!bookId) return found;
        const CHUNK = 200;
        for (let start = 0; start < chapters.length; start += CHUNK) {
            const slice = chapters.slice(start, start + CHUNK);
            const ids = slice.map(ch => String(ch.id || "")).filter(Boolean);
            if (!ids.length) continue;
            let payload = null;
            for (let attempt = 0; attempt < 4; attempt += 1) {
                try {
                    const response = await fetch(
                        `/api/v1/chapters/full?book_id=${encodeURIComponent(bookId)}&item_ids=${encodeURIComponent(ids.join(","))}`,
                        { cache: "no-store" }
                    );
                    if (!response.ok) throw new Error(`HTTP ${response.status}`);
                    payload = await response.json();
                    if (payload && payload.code !== undefined && payload.code !== 0 && payload.code !== 200) {
                        throw new Error(payload.message || "批量获取失败");
                    }
                    break;
                } catch (_) {
                    payload = null;
                    if (attempt < 3) await sleep(400 * (attempt + 1));
                }
            }
            if (payload) {
                const data = payload.data || payload;
                const infos = data.item_infos || data;
                if (Array.isArray(infos)) {
                    for (const item of infos) {
                        const id = String(item?.item_id ?? item?.itemId ?? item?.id ?? "");
                        if (id && item?.content) found.set(id, toPlainText(item.content, item.title || ""));
                    }
                } else if (infos && typeof infos === "object") {
                    for (const [id, item] of Object.entries(infos)) {
                        if (item?.content) found.set(String(id), toPlainText(item.content, item?.title || ""));
                    }
                }
            }
            notify(`正在批量获取章节 ${Math.min(start + CHUNK, chapters.length)}/${chapters.length}...`);
        }
        return found;
    }

    function xhtmlChapter(chapter, index) {
        const paras = paragraphsOf(chapter).map(p => {
            // Preserve the plain text; escape everything so no script can run.
            const lines = p.split("\n").map(escapeXml).join("<br/>");
            return `<p>${lines}</p>`;
        }).join("\n");
        return `<?xml version="1.0" encoding="UTF-8"?>\n` +
            `<!DOCTYPE html>\n` +
            `<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="zh-CN">\n` +
            `<head><title>${escapeXml(chapter.title)}</title><meta charset="utf-8"/>` +
            `<link rel="stylesheet" type="text/css" href="style.css"/></head>\n` +
            `<body><h1>${escapeXml(chapter.title)}</h1>\n${paras}\n</body></html>`;
    }

    // ---------------------------------------------------------------- exporters
    function buildTxt(book) {
        const parts = [`书名：${book.title}`];
        if (book.description) parts.push("", `简介：`, book.description);
        parts.push("");
        for (const chapter of book.chapters) {
            parts.push("", `────── ${chapter.title} ──────`, "");
            // Chinese TXT convention: paragraphs open with two ideographic
            // spaces, so readers that ignore CSS still see book typography.
            for (const para of paragraphsOf(chapter)) parts.push(`　　${para}`);
        }
        return new Blob([parts.join("\n")], { type: "text/plain;charset=utf-8" });
    }

    function buildMarkdown(book) {
        const parts = [`# ${book.title}`, ""];
        if (book.description) parts.push(`> ${book.description}`, "");
        for (const chapter of book.chapters) {
            parts.push(`## ${chapter.title}`, "");
            parts.push(paragraphsOf(chapter).join("\n\n"), "");
        }
        return new Blob([parts.join("\n")], { type: "text/markdown;charset=utf-8" });
    }

    function buildHtml(book) {
        const chapters = book.chapters;
        const toc = chapters.map((c, i) => `<li><a href="#ch${i}">${escapeXml(c.title)}</a></li>`).join("");
        const body = chapters.map((c, i) => {
            const paras = paragraphsOf(c).map(p => `<p>${escapeXml(p)}</p>`).join("\n");
            return `<section id="ch${i}"><h2>${escapeXml(c.title)}</h2>${paras}</section>`;
        }).join("\n");
        const html = `<!DOCTYPE html><html lang="zh-CN"><head><meta charset="utf-8">` +
            `<meta name="viewport" content="width=device-width,initial-scale=1">` +
            `<title>${escapeXml(book.title)}</title><style>` +
            `body{font-family:serif;line-height:1.9;max-width:720px;margin:40px auto;padding:0 20px;color:#1f2937;line-break:strict}` +
            `h1{text-align:center;margin:1em 0 .5em}` +
            `h2{text-align:center;font-size:1.35em;margin:1.8em 0 1.2em}` +
            `p{text-indent:2em;margin:0 0 1em;text-align:justify}` +
            `nav{background:#f7f9fc;padding:16px 24px;border-radius:12px;margin:0 0 2em}` +
            `nav ol{margin:8px 0 0;padding-left:1.4em;line-height:1.8}` +
            `section{margin:0 0 3em}` +
            `</style></head><body><h1>${escapeXml(book.title)}</h1><nav><strong>目录</strong><ol>${toc}</ol></nav>${body}</body></html>`;
        return new Blob([html], { type: "text/html;charset=utf-8" });
    }

    function buildEpub(book) {
        const enc = new TextEncoder();
        const chapters = book.chapters;
        const uid = `urn:uuid:tomato-reader-${Date.now()}-${Math.floor(Math.random() * 1e6)}`;
        const manifest = chapters.map((_, i) => `<item id="ch${i}" href="ch${i}.xhtml" media-type="application/xhtml+xml"/>`).join("\n");
        const spine = chapters.map((_, i) => `<itemref idref="ch${i}"/>`).join("\n");
        const navPoints = chapters.map((c, i) => `<li><a href="ch${i}.xhtml">${escapeXml(c.title)}</a></li>`).join("");

        const container = `<?xml version="1.0" encoding="UTF-8"?>\n` +
            `<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">` +
            `<rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>`;
        const opf = `<?xml version="1.0" encoding="UTF-8"?>\n` +
            `<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="bookid">` +
            `<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">` +
            `<dc:identifier id="bookid">${uid}</dc:identifier>` +
            `<dc:title>${escapeXml(book.title)}</dc:title>` +
            `<dc:language>zh-CN</dc:language>` +
            `<dc:description>${escapeXml(book.description || "")}</dc:description>` +
            `<meta property="dcterms:modified">${new Date().toISOString().replace(/\.\d+Z$/, "Z")}</meta>` +
            `</metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>` +
            `<item id="title" href="title.xhtml" media-type="application/xhtml+xml"/>` +
            `<item id="css" href="style.css" media-type="text/css"/>\n${manifest}</manifest>` +
            `<spine>\n<itemref idref="title"/>${spine}\n</spine></package>`;
        const nav = `<?xml version="1.0" encoding="UTF-8"?>\n` +
            `<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="zh-CN"><head><title>目录</title>` +
            `<link rel="stylesheet" type="text/css" href="style.css"/></head>` +
            `<body><nav epub:type="toc" xmlns:epub="http://www.idpf.org/2007/ops"><h1>目录</h1><ol>${navPoints}</ol></nav></body></html>`;
        const titlePage = `<?xml version="1.0" encoding="UTF-8"?>\n` +
            `<!DOCTYPE html>\n` +
            `<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="zh-CN">\n` +
            `<head><title>${escapeXml(book.title)}</title>` +
            `<link rel="stylesheet" type="text/css" href="style.css"/></head>\n` +
            `<body class="title-page"><h1>${escapeXml(book.title)}</h1>` +
            (book.description ? `<p class="description">${escapeXml(book.description)}</p>` : "") +
            `</body></html>`;
        const css = `body{font-family:serif;line-height:1.9;margin:1.5em 2em;line-break:strict}` +
            `p{text-indent:2em;margin:0 0 .9em;text-align:justify}` +
            `h1{text-indent:0;text-align:center;font-size:1.35em;line-height:1.5;margin:1.6em 0 1.4em}` +
            `body.title-page{text-align:center;margin-top:8em}` +
            `body.title-page h1{font-size:1.8em;margin:0 0 2em}` +
            `body.title-page p{text-indent:0;text-align:center;color:#666}`;

        const entries = [
            { name: "mimetype", data: enc.encode("application/epub+zip") },
            { name: "META-INF/container.xml", data: container },
            { name: "OEBPS/content.opf", data: opf },
            { name: "OEBPS/nav.xhtml", data: nav },
            { name: "OEBPS/title.xhtml", data: titlePage },
            { name: "OEBPS/style.css", data: css }
        ];
        chapters.forEach((chapter, i) => entries.push({ name: `OEBPS/ch${i}.xhtml`, data: xhtmlChapter(chapter, i) }));
        return zipEntries(entries);
    }

    const FORMATS = {
        txt: { label: "TXT 文本", ext: "txt", mime: "text/plain;charset=utf-8", build: buildTxt },
        epub: { label: "EPUB 电子书", ext: "epub", mime: "application/epub+zip", build: buildEpub },
        html: { label: "HTML 网页", ext: "html", mime: "text/html;charset=utf-8", build: buildHtml },
        md: { label: "Markdown", ext: "md", mime: "text/markdown;charset=utf-8", build: buildMarkdown }
    };

    function download(book, format) {
        const spec = FORMATS[format];
        if (!spec) throw new Error(`不支持的格式：${format}`);
        const blob = spec.build(book);
        const url = URL.createObjectURL(blob);
        const a = document.createElement("a");
        a.href = url;
        a.download = `${safeFileName(book.title)}.${spec.ext}`;
        document.body.appendChild(a);
        a.click();
        a.remove();
        setTimeout(() => URL.revokeObjectURL(url), 1000);
    }

    // Shared online-book export. Bulk-fetch first so a 1000-chapter book makes
    // a handful of signed requests instead of 1000; only the gaps are retried
    // one by one with a longer, jittered backoff.
    async function exportOnlineBook(options) {
        const { title, chapters: rawChapters, format, fetchChapter, toast, bookId } = options;
        const notify = typeof toast === "function" ? toast : () => {};
        if (!window.TomatoReaderBookExport) {
            notify("导出模块未加载");
            return 0;
        }
        if (!Array.isArray(rawChapters) || !rawChapters.length) {
            notify("没有可导出的章节");
            return 0;
        }
        const seen = new Set();
        const chapters = rawChapters.filter(chapter => {
            const id = String(chapter?.id || "");
            if (!id || seen.has(id)) return false;
            seen.add(id);
            return true;
        });
        if (!chapters.length) {
            notify("目录中没有有效的章节 ID");
            return 0;
        }
        const total = chapters.length;
        const outputs = new Array(total);
        const failed = [];
        let done = 0;

        const bulk = await fetchBulkChapters(bookId, chapters, notify);
        chapters.forEach((chapter, index) => {
            const text = bulk.get(String(chapter.id || ""));
            if (text) {
                outputs[index] = { title: chapter.title, content: text };
                done += 1;
            }
        });

        const missing = [];
        for (let index = 0; index < total; index += 1) {
            if (!outputs[index]) missing.push(index);
        }
        if (missing.length) {
            notify(`批量获取 ${done}/${total} 章，正在补抓 ${missing.length} 章...`);
        } else {
            notify(`批量获取完成，共 ${done} 章`);
        }

        let next = 0;
        async function worker() {
            while (next < missing.length) {
                const index = missing[next++];
                const chapter = chapters[index];
                let text = null;
                for (let attempt = 0; attempt < 4; attempt += 1) {
                    try {
                        const normalized = toPlainText(await fetchChapter(chapter), chapter.title);
                        if (normalized) {
                            text = normalized;
                            break;
                        }
                    } catch (_) { /* retried below */ }
                    if (attempt < 3) await sleep(Math.min(400 * (attempt + 1), 2000));
                }
                if (text) outputs[index] = { title: chapter.title, content: text };
                else failed.push(chapter.title || `第 ${index + 1} 章`);
                done += 1;
                if (done % 10 === 0 || done === total) {
                    notify(`正在导出 ${done}/${total} 章${failed.length ? `（失败 ${failed.length}）` : ""}...`);
                }
            }
        }
        if (missing.length) {
            await Promise.all(Array.from({ length: Math.min(2, missing.length) }, () => worker()));
        }

        const valid = outputs.filter(Boolean);
        if (!valid.length) {
            notify(`导出失败：${total} 章全部获取失败`);
            return 0;
        }
        try {
            download({ title, chapters: valid }, format);
            notify(failed.length
                ? `已导出 ${valid.length} 章，${failed.length} 章失败：${failed.slice(0, 5).join("、")}${failed.length > 5 ? "…" : ""}（再次导出可重试）`
                : `导出完成，共 ${valid.length} 章`);
            return valid.length;
        } catch (error) {
            notify(`导出失败：${error.message || error}`);
            return 0;
        }
    }

    root.TomatoReaderBookExport = Object.freeze({ formats: FORMATS, download, exportOnlineBook, safeFileName });
})(window);
