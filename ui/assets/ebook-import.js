// Local ebook import: parse TXT / Markdown / HTML / EPUB into the reader's
// chapter model: [{ title, content }]. No external libraries: EPUB is a ZIP,
// and we decode both STORED and DEFLATE entries using DecompressionStream,
// which WebView2 (Chromium) provides natively.
(function (root) {
    "use strict";

    const decoder = new TextDecoder("utf-8");

    // Chinese TXT files are often GBK/GB18030 rather than UTF-8. Try strict
    // UTF-8 first (BOM or validation), then fall back to GB18030, which covers
    // GBK and GB2312. A leading BOM is stripped from every variant.
    function decodeText(bytes) {
        const view = new Uint8Array(bytes);
        if (view[0] === 0xEF && view[1] === 0xBB && view[2] === 0xBF) {
            return decoder.decode(view.subarray(3));
        }
        try {
            return new TextDecoder("utf-8", { fatal: true }).decode(view);
        } catch (_) {
            try {
                return new TextDecoder("gb18030").decode(view);
            } catch (_) {
                return decoder.decode(view);
            }
        }
    }

    // ------------------------------------------------------------------ covers
    // Self-contained SVG cover for books without embedded artwork (TXT / MD /
    // HTML, or EPUBs that have no cover image). Kept as a data URL so it
    // survives IndexedDB persistence and needs no network access.
    function defaultCover(title, label) {
        const chars = Array.from(String(title || "本地电子书").trim());
        const lines = [];
        for (let i = 0; i < chars.length && lines.length < 3; i += 9) {
            lines.push(chars.slice(i, i + 9).join(""));
        }
        if (!lines.length) lines.push("本地电子书");
        const esc = (s) => String(s).replace(/[<>&"']/g, (c) => ({
            "<": "&lt;", ">": "&gt;", "&": "&amp;", '"': "&quot;", "'": "&apos;",
        })[c]);
        const titleSvg = lines.map((line, i) =>
            `<text x="135" y="${162 + i * 34}" text-anchor="middle" font-size="21" font-family="sans-serif" fill="#fff">${esc(line)}</text>`
        ).join("");
        const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="270" height="360" viewBox="0 0 270 360"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#ff7a59"/><stop offset="1" stop-color="#d92d20"/></linearGradient></defs><rect width="270" height="360" rx="8" fill="url(#g)"/><rect x="18" y="18" width="234" height="324" rx="4" fill="none" stroke="rgba(255,255,255,.35)"/>${titleSvg}<text x="135" y="326" text-anchor="middle" font-size="12" font-family="sans-serif" fill="rgba(255,255,255,.75)">${esc(label || "本地书")}</text></svg>`;
        return "data:image/svg+xml;charset=utf-8," + encodeURIComponent(svg);
    }

    function isDocItem(item) {
        return !!item && (/xhtml|html/i.test(item.type || "") || /\.(x?html|htm)$/i.test(item.href || ""));
    }

    const MIME_BY_EXT = {
        jpg: "image/jpeg", jpeg: "image/jpeg", png: "image/png",
        gif: "image/gif", webp: "image/webp", svg: "image/svg+xml",
    };

    function imageMime(declared, href) {
        if (declared && /^image\//i.test(declared)) return declared.toLowerCase();
        const ext = String(href || "").split(/[?#]/)[0].split(".").pop().toLowerCase();
        return MIME_BY_EXT[ext] || "";
    }

    function bytesToDataUrl(bytes, mime) {
        let binary = "";
        const CHUNK = 0x8000;
        for (let i = 0; i < bytes.length; i += CHUNK) {
            binary += String.fromCharCode.apply(null, bytes.subarray(i, i + CHUNK));
        }
        return `data:${mime};base64,${btoa(binary)}`;
    }

    // Downscale embedded cover art to a small JPEG data URL. Book covers are
    // often multi-megabyte; a thumbnail keeps shelf rendering fast and IndexedDB
    // usage modest.
    async function coverDataUrl(entry, href, declaredType) {
        const bytes = await inflateRaw(entry.data, entry.method);
        const mime = imageMime(declaredType, href);
        if (!mime) return "";
        if (mime === "image/svg+xml") return bytesToDataUrl(bytes, mime);
        let url = "";
        try {
            url = URL.createObjectURL(new Blob([bytes], { type: mime }));
            const img = await new Promise((resolve, reject) => {
                const image = new Image();
                image.onload = () => resolve(image);
                image.onerror = () => reject(new Error("cover decode failed"));
                image.src = url;
            });
            const canvas = document.createElement("canvas");
            canvas.width = 270;
            canvas.height = 360;
            const ctx = canvas.getContext("2d");
            ctx.fillStyle = "#fff";
            ctx.fillRect(0, 0, 270, 360);
            const scale = Math.min(270 / img.naturalWidth, 360 / img.naturalHeight);
            const w = img.naturalWidth * scale;
            const h = img.naturalHeight * scale;
            ctx.drawImage(img, (270 - w) / 2, (360 - h) / 2, w, h);
            return canvas.toDataURL("image/jpeg", 0.82);
        } catch (_) {
            return bytesToDataUrl(bytes, mime);
        } finally {
            if (url) URL.revokeObjectURL(url);
        }
    }

    // Resolve an OPF manifest item to a cover data URL. Some books point
    // <meta name="cover"> at an XHTML page rather than the image itself.
    async function itemCover(item, opfPath, files) {
        if (!item) return "";
        const entry = findEntry(files, resolvePath(opfPath, item.href));
        if (!entry) return "";
        if (!/^image\//i.test(item.type) && !isDocItem(item)) {
            return coverDataUrl(entry, item.href, item.type);
        }
        if (isDocItem(item)) {
            const html = decoder.decode(await inflateRaw(entry.data, entry.method));
            const doc = new DOMParser().parseFromString(html, "text/html");
            const img = doc.querySelector("img");
            if (img) {
                const imgHref = img.getAttribute("src") || "";
                const imgEntry = findEntry(files, resolvePath(opfPath, imgHref));
                if (imgEntry) return coverDataUrl(imgEntry, imgHref, "");
            }
            return "";
        }
        return coverDataUrl(entry, item.href, item.type);
    }

    function stripHtml(html) {
        const doc = new DOMParser().parseFromString(html, "text/html");
        doc.querySelectorAll("script,style,nav").forEach(n => n.remove());
        const blocks = [];
        doc.body.querySelectorAll("p,div,h1,h2,h3,h4,li,blockquote,br").forEach(node => {
            if (node.tagName === "BR") blocks.push("\n");
            else blocks.push(`\n${node.textContent}\n`);
        });
        const text = blocks.length ? blocks.join("") : doc.body.textContent;
        return text.split(/\n+/).map(s => s.replace(/\s+/g, " ").trim()).filter(Boolean).join("\n");
    }

    // Chinese web novels mark chapters in many ways. Recognise the common
    // ones so a whole-book TXT becomes navigable chapters instead of one giant
    // chapter that renders slowly. Fall back to a single chapter when no
    // heading pattern is found.
    function splitLongText(text, title) {
        const lines = text.split(/\r?\n/);
        const patterns = [
            /^\s*(第[零一二三四五六七八九十百千万\d〇两]+[章节回卷篇部集]+[^\n]{0,40})\s*$/,
            /^\s*(Chapter\s+\d+[^\n]{0,40})\s*$/i,
            /^\s*(CHAPTER\s+[IVXLCDM]+[^\n]{0,40})\s*$/,
            /^\s*(\d{1,4}[、.．]\s*[^\n]{1,40})\s*$/,
        ];
        const isHeading = (line) => patterns.some((re) => re.test(line));
        const chapters = [];
        let current = { title: title || "正文", lines: [] };
        for (const line of lines) {
            if (isHeading(line)) {
                if (current.lines.length) chapters.push({ title: current.title, content: current.lines.join("\n") });
                current = { title: line.trim(), lines: [] };
            } else if (line.trim()) {
                current.lines.push(line.trim());
            }
        }
        if (current.lines.length) chapters.push({ title: current.title, content: current.lines.join("\n") });
        if (chapters.length <= 1) {
            const paras = lines.map(s => s.trim()).filter(Boolean);
            return [{ title: title || "正文", content: paras.join("\n") }];
        }
        return chapters;
    }

    function parseMarkdown(text, title) {
        const chapters = [];
        let current = { title: title || "正文", lines: [] };
        for (const line of text.split(/\r?\n/)) {
            const heading = line.match(/^#{1,3}\s+(.+)$/);
            if (heading) {
                if (current.lines.length) chapters.push({ title: current.title, content: current.lines.join("\n") });
                current = { title: heading[1].trim(), lines: [] };
            } else if (line.trim()) {
                current.lines.push(line.trim());
            }
        }
        if (current.lines.length) chapters.push({ title: current.title, content: current.lines.join("\n") });
        return chapters.length ? chapters : splitLongText(text, title);
    }

    // ------------------------------------------------------------------ ZIP reader
    function dosDate(dos) {
        const year = ((dos >> 9) & 0x7F) + 1980;
        const month = (dos >> 5) & 0x0F;
        const day = dos & 0x1F;
        return new Date(year, month - 1, day);
    }

    async function inflateRaw(bytes, method) {
        if (method === 0) return bytes;
        if (method === 8 && root.DecompressionStream) {
            const stream = new Blob([bytes]).stream().pipeThrough(new DecompressionStream("deflate-raw"));
            return new Uint8Array(await new Response(stream).arrayBuffer());
        }
        throw new Error("该 EPUB 使用了不支持的压缩方式");
    }

    async function readZip(buffer) {
        const view = new DataView(buffer);
        const bytes = new Uint8Array(buffer);
        // Find End of Central Directory signature.
        let eocd = -1;
        for (let i = bytes.length - 22; i >= Math.max(0, bytes.length - 65557); i -= 1) {
            if (view.getUint32(i, true) === 0x06054B50) { eocd = i; break; }
        }
        if (eocd < 0) throw new Error("不是有效的 EPUB/ZIP 文件");
        const count = view.getUint16(eocd + 10, true);
        let offset = view.getUint32(eocd + 16, true);
        const files = new Map();
        for (let n = 0; n < count; n += 1) {
            if (view.getUint32(offset, true) !== 0x02014B50) break;
            const method = view.getUint16(offset + 10, true);
            const compSize = view.getUint32(offset + 20, true);
            const nameLen = view.getUint16(offset + 28, true);
            const extraLen = view.getUint16(offset + 30, true);
            const commentLen = view.getUint16(offset + 32, true);
            const localOffset = view.getUint32(offset + 42, true);
            const name = decoder.decode(bytes.subarray(offset + 46, offset + 46 + nameLen));
            const localNameLen = view.getUint16(localOffset + 26, true);
            const localExtraLen = view.getUint16(localOffset + 28, true);
            const dataStart = localOffset + 30 + localNameLen + localExtraLen;
            const compressed = bytes.subarray(dataStart, dataStart + compSize);
            files.set(name, { method, data: compressed });
            offset += 46 + nameLen + extraLen + commentLen;
        }
        return files;
    }

    function resolvePath(base, href) {
        const url = new URL(href, `https://epub.local/${base}`);
        let path = url.pathname.replace(/^\//, "");
        try { path = decodeURIComponent(path); } catch (_) { /* keep raw name */ }
        return path;
    }

    // Zip entries are keyed by exact byte-name; try the decoded path and a few
    // normalisations before giving up.
    function findEntry(files, path) {
        if (files.has(path)) return files.get(path);
        const trimmed = path.replace(/^\.\//, "").replace(/^\//, "");
        if (files.has(trimmed)) return files.get(trimmed);
        const target = trimmed.toLowerCase();
        for (const [name, entry] of files) {
            if (name.toLowerCase() === target) return entry;
        }
        return null;
    }

    // Parse XML with an HTML fallback: HTML parsing tolerates unescaped `&` and
    // other malformed markup common in the wild, while still exposing the same
    // attributes through getAttribute for our narrow needs.
    function parseXml(text) {
        const xmlDoc = new DOMParser().parseFromString(text, "application/xml");
        if (!xmlDoc.querySelector("parsererror")) return xmlDoc;
        return new DOMParser().parseFromString(text, "text/html");
    }

    // Match elements by local name so namespace prefixes (opf:item, dc:title)
    // do not break parsing. Compare case-insensitively because the HTML
    // fallback lowercases tag names.
    function byLocalName(doc, name) {
        const target = name.toLowerCase();
        return Array.from(doc.getElementsByTagName("*"))
            .filter(el => (el.localName || "").toLowerCase() === target);
    }

    async function parseEpub(buffer) {
        const files = await readZip(buffer);
        const containerName = [...files.keys()].find(n => /META-INF\/container\.xml$/i.test(n));
        if (!containerName) throw new Error("EPUB 缺少 container.xml");
        const container = decoder.decode(await inflateRaw(files.get(containerName).data, files.get(containerName).method));
        const containerDoc = parseXml(container);
        const rootfile = byLocalName(containerDoc, "rootfile")
            .find(el => (el.getAttribute("full-path") || "").toLowerCase().endsWith(".opf"))
            || byLocalName(containerDoc, "rootfile")[0];
        const opfPath = rootfile?.getAttribute("full-path");
        if (!opfPath) throw new Error("EPUB 的 container.xml 无效");
        const opfEntry = findEntry(files, opfPath) || files.get(opfPath);
        if (!opfEntry) throw new Error("EPUB 缺少 OPF 文件");
        const opf = decoder.decode(await inflateRaw(opfEntry.data, opfEntry.method));
        const opfDoc = parseXml(opf);

        const titleEl = byLocalName(opfDoc, "title")[0];
        const bookTitle = titleEl ? stripHtml(titleEl.textContent) : "本地电子书";

        // Keep every manifest item: we need image entries for the cover as well
        // as document entries for the reading order.
        const manifest = new Map();
        for (const node of byLocalName(opfDoc, "item")) {
            const id = node.getAttribute("id");
            const href = node.getAttribute("href");
            const type = (node.getAttribute("media-type") || "").toLowerCase();
            if (id && href) manifest.set(id, { id, href, type });
        }

        // Spine defines reading order; skip non-linear items.
        const spine = [];
        for (const node of byLocalName(opfDoc, "itemref")) {
            if ((node.getAttribute("linear") || "yes").toLowerCase() === "no") continue;
            const item = manifest.get(node.getAttribute("idref"));
            if (item && isDocItem(item)) spine.push(item);
        }
        if (!spine.length) {
            for (const item of manifest.values()) if (isDocItem(item)) spine.push(item);
        }

        // Cover: OPF <meta name="cover"> is the standard; some books use
        // <guide><reference type="cover"> or just name an image "cover".
        let cover = "";
        const coverMeta = byLocalName(opfDoc, "meta")
            .find(el => (el.getAttribute("name") || "").toLowerCase() === "cover");
        if (coverMeta) {
            cover = await itemCover(manifest.get(coverMeta.getAttribute("content")), opfPath, files);
        }
        if (!cover) {
            const guideCover = byLocalName(opfDoc, "reference")
                .find(el => (el.getAttribute("type") || "").toLowerCase() === "cover");
            if (guideCover) {
                const href = guideCover.getAttribute("href") || "";
                const path = resolvePath(opfPath, href);
                const entry = findEntry(files, path);
                if (entry) cover = await coverDataUrl(entry, href, "");
            }
        }
        if (!cover) {
            for (const item of manifest.values()) {
                if (!/^image\//i.test(item.type) && !/\.(jpe?g|png|webp|gif|svg)$/i.test(item.href)) continue;
                if (!/cover/i.test(`${item.id} ${item.href}`)) continue;
                cover = await itemCover(item, opfPath, files);
                if (cover) break;
            }
        }
        if (!cover) cover = defaultCover(bookTitle, "EPUB");

        const PLACEHOLDER_TITLES = /^(cover|chapter|section|page|title|目录|封面|正文|untitled)$/i;
        const meaningful = (text) => {
            const value = String(text || "").trim();
            if (!value || PLACEHOLDER_TITLES.test(value) || /^\d+$/.test(value)) return null;
            return value;
        };

        const chapters = [];
        for (let i = 0; i < spine.length; i += 1) {
            const item = spine[i];
            const path = resolvePath(opfPath, item.href);
            const entry = findEntry(files, path);
            if (!entry) continue;
            const xhtml = decoder.decode(await inflateRaw(entry.data, entry.method));
            // Parse as HTML: it tolerates malformed XHTML and still gives us the
            // text nodes we need.
            const doc = new DOMParser().parseFromString(xhtml, "text/html");
            const clone = doc.body ? doc.body.cloneNode(true) : doc.documentElement.cloneNode(true);
            clone.querySelectorAll("script,style").forEach(n => n.remove());

            // Prefer a real heading inside the body. Many EPUBs set every
            // chapter's <head><title> to "cover" or "chapter", which is useless
            // in the table of contents; ignore those.
            let title = null;
            for (const node of Array.from(clone.querySelectorAll("h1,h2,h3,h4"))) {
                title = meaningful(node.textContent);
                if (title) break;
            }
            if (!title) {
                const headTitle = doc.querySelector("head title");
                title = meaningful(headTitle?.textContent);
            }
            if (!title) {
                const fileName = (item.href || "").split("/").pop().replace(/\.[^.]+$/, "");
                title = meaningful(fileName) || `第 ${i + 1} 章`;
            }
            chapters.push({ title, content: stripHtml(clone.innerHTML) });
        }

        if (!chapters.length) throw new Error("EPUB 中没有可读取的章节");
        return { title: bookTitle, cover, chapters };
    }

    async function importFile(file) {
        const name = file.name || "";
        const lower = name.toLowerCase();
        if (/\.azw3$|\.azw$|\.mobi$/.test(lower)) {
            if (!root.TomatoReaderAZW3) throw new Error("AZW3 解析模块未加载");
            const book = await root.TomatoReaderAZW3.parseAzw3(file);
            if (!book.cover) book.cover = defaultCover(book.title, "AZW3/MOBI");
            return book;
        }
        if (/\.epub$/.test(lower)) return await parseEpub(await file.arrayBuffer());
        const buffer = await file.arrayBuffer();
        const text = decodeText(buffer);
        const title = name.replace(/\.[^.]+$/, "");
        const kind = /\.md$|\.markdown$/.test(lower) ? "Markdown"
            : /\.htm$|\.html$/.test(lower) ? "HTML" : "TXT";
        const cover = defaultCover(title, kind);
        if (/\.md$|\.markdown$/.test(lower)) return { title, cover, chapters: parseMarkdown(text, title) };
        if (/\.htm$|\.html$/.test(lower)) return { title, cover, chapters: [{ title, content: stripHtml(text) }] };
        return { title, cover, chapters: splitLongText(text, title) };
    }

    root.TomatoReaderBookImport = Object.freeze({ importFile, defaultCover });
})(window);
