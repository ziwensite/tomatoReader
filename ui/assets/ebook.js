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

    function paragraphsOf(chapter) {
        const text = String(chapter.content || "");
        return text.split(/\r?\n+/).map(p => p.trim()).filter(Boolean);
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
            `<head><title>${escapeXml(chapter.title)}</title><meta charset="utf-8"/></head>\n` +
            `<body><h1>${escapeXml(chapter.title)}</h1>\n${paras}\n</body></html>`;
    }

    // ---------------------------------------------------------------- exporters
    function buildTxt(book) {
        const parts = [`书名：${book.title}`, `简介：\n${book.description || ""}`, ""];
        for (const chapter of book.chapters) {
            parts.push(chapter.title);
            for (const para of paragraphsOf(chapter)) parts.push(`    ${para}`);
            parts.push("");
        }
        return new Blob([parts.join("\n")], { type: "text/plain;charset=utf-8" });
    }

    function buildMarkdown(book) {
        const parts = [`# ${book.title}`, "", `> ${book.description || ""}`, ""];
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
            `body{font-family:serif;line-height:1.9;max-width:720px;margin:40px auto;padding:0 20px;color:#1f2937}` +
            `h1{text-align:center}p{text-indent:2em;margin:0 0 1em}nav{background:#f7f9fc;padding:16px;border-radius:12px}` +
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
            `<item id="css" href="style.css" media-type="text/css"/>\n${manifest}</manifest>` +
            `<spine>\n${spine}</spine></package>`;
        const nav = `<?xml version="1.0" encoding="UTF-8"?>\n` +
            `<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="zh-CN"><head><title>目录</title></head>` +
            `<body><nav epub:type="toc" xmlns:epub="http://www.idpf.org/2007/ops"><h1>目录</h1><ol>${navPoints}</ol></nav></body></html>`;
        const css = `body{font-family:serif;line-height:1.9;margin:2em}p{text-indent:2em;margin:0 0 1em}h1{text-indent:0}`;

        const entries = [
            { name: "mimetype", data: enc.encode("application/epub+zip") },
            { name: "META-INF/container.xml", data: container },
            { name: "OEBPS/content.opf", data: opf },
            { name: "OEBPS/nav.xhtml", data: nav },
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

    root.TomatoReaderBookExport = Object.freeze({ formats: FORMATS, download, safeFileName });
})(window);
