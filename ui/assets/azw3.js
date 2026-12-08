// AZW3 / MOBI (KF8) reader: parse the PalmDB container, decode PalmDoc-compressed
// text records, and produce the reader's chapter model: [{ title, content }].
// DRM-protected books are detected and rejected with a clear message; we never
// attempt to circumvent encryption. Pure JS, no dependencies.
(function (root) {
    "use strict";

    const decoder = new TextDecoder("utf-8");

    // PalmDoc decompression (the classic LZ77 variant used by MOBI/AZW3 text
    // records). `overlap` is the multibyte-overlap count from the KF8 header.
    function palmdocDecompress(data, overlap) {
        overlap = overlap || 0;
        const out = [];
        let i = 0;
        while (i < data.length) {
            const c = data[i++];
            if (c === 0) {
                out.push(0);
            } else if (c <= 8) {
                for (let n = 0; n < c; n += 1) out.push(data[i++]);
            } else if (c <= 0x7F) {
                out.push(c);
            } else if (c <= 0xBF) {
                if (i >= data.length) break;
                const c2 = data[i++];
                const distance = ((c << 8) | c2) >> 3;
                const length = (c2 & 0x07) + 3;
                for (let n = 0; n < length; n += 1) {
                    const idx = out.length - distance - overlap;
                    out.push(idx >= 0 ? out[idx] : 0x20);
                }
            } else {
                out.push(0x20, c ^ 0x80);
            }
        }
        return new Uint8Array(out);
    }

    // Decode bytes as UTF-8 or cp1252 based on MOBI's text encoding field.
    function decodeText(bytes, encoding) {
        if (encoding === 65001) return decoder.decode(bytes);
        // 1252 = Windows-1252 (MOBI's default for Latin text).
        let s = "";
        for (const b of bytes) {
            s += String.fromCharCode(b);
        }
        if (root.TextDecoder) {
            try {
                return new TextDecoder("windows-1252").decode(bytes);
            } catch (_) { /* fall through */ }
        }
        return s;
    }

    function stripHtml(html) {
        const doc = new DOMParser().parseFromString(html, "text/html");
        // `mbp:pagebreak` is not a valid selector in an HTML document and makes
        // querySelectorAll throw "unrecognised attribute/selector". Match by
        // local tag name instead so MOBI/AZW3 imports do not fail here.
        doc.querySelectorAll("script,style").forEach(n => n.remove());
        Array.from(doc.getElementsByTagName("*"))
            .filter(n => (n.localName || "").toLowerCase() === "pagebreak")
            .forEach(n => n.remove());
        const blocks = [];
        doc.body.querySelectorAll("p,div,h1,h2,h3,h4,li,blockquote,br").forEach(node => {
            blocks.push(node.tagName === "BR" ? "\n" : `\n${node.textContent}\n`);
        });
        const text = blocks.length ? blocks.join("") : doc.body.textContent;
        return text.split(/\n+/).map(s => s.replace(/\s+/g, " ").trim()).filter(Boolean).join("\n");
    }

    // EXTH metadata: record type 503 = title, 504 = author (also 100/101 legacy).
    function parseExth(record0, start) {
        const view = new DataView(record0.buffer, record0.byteOffset, record0.byteLength);
        if (start + 12 > record0.length) return {};
        const id = String.fromCharCode(...record0.subarray(start, start + 4));
        if (id !== "EXTH") return {};
        const count = view.getUint32(start + 8);
        let p = start + 12;
        const meta = {};
        for (let n = 0; n < count && p + 8 <= record0.length; n += 1) {
            const type = view.getUint32(p);
            const len = view.getUint32(p + 4);
            if (len < 8 || p + len > record0.length) break;
            const data = record0.subarray(p + 8, p + len);
            if ([100, 503].includes(type)) meta.title = decoder.decode(data).trim();
            if ([101, 504].includes(type)) meta.author = decoder.decode(data).trim();
            p += len;
        }
        return meta;
    }

    async function parseAzw3(file) {
        const buffer = await file.arrayBuffer();
        const view = new DataView(buffer);
        const bytes = new Uint8Array(buffer);
        if (bytes.length < 78 + 16) throw new Error("不是有效的 AZW3/MOBI 文件");

        // PalmDB header: numRecords at offset 76 (big-endian u16).
        const numRecords = view.getUint16(76);
        if (numRecords < 2) throw new Error("AZW3 文件没有正文记录");

        const records = [];
        for (let n = 0; n < numRecords; n += 1) {
            const off = 78 + n * 8;
            if (off + 8 > bytes.length) break;
            const start = view.getUint32(off);
            const end = n + 1 < numRecords ? view.getUint32(off + 8) : bytes.length;
            records.push(bytes.subarray(start, Math.min(end, bytes.length)));
        }
        if (records.length < 2) throw new Error("AZW3 记录表损坏");

        const r0 = records[0];
        const rv = new DataView(r0.buffer, r0.byteOffset, r0.byteLength);
        const compression = rv.getUint16(0);
        const textLength = rv.getUint32(4);
        const recordCount = rv.getUint16(8);
        const encryption = rv.getUint16(12);
        if (encryption !== 0) {
            throw new Error("此 AZW3 文件受 DRM 保护，无法在离线阅读器中打开（请使用去除 DRM 后的副本）");
        }

        // MOBI header starts at offset 16; text encoding at +28 (0xF0-0xC8),
        // EXTH flags at +20. These offsets are stable across MOBI6/KF8.
        const mobiBase = 16;
        const identifier = String.fromCharCode(...r0.subarray(mobiBase, mobiBase + 4));
        const textEncoding = rv.getUint32(mobiBase + 28) === 65001 ? 65001 : 1252;
        const exthFlag = rv.getUint32(mobiBase + 20);
        const mobiHeaderLength = rv.getUint32(mobiBase + 4);
        let meta = {};
        if (exthFlag & 0x40) {
            meta = parseExth(r0, mobiBase + mobiHeaderLength);
        }

        // KF8 header (if present) carries multibyte overlap at +0x20 from its
        // own "KF8\0" magic. Locate it heuristically inside record 0.
        let overlap = 0;
        for (let p = 0xF0; p + 0x24 < r0.length && p < 0x400; p += 4) {
            if (r0[p] === 0x4B && r0[p + 1] === 0x46 && r0[p + 2] === 0x38) {
                overlap = rv.getUint32(p + 0x20);
                break;
            }
        }
        if (overlap > 8) overlap = 0;

        // Assemble text records. KF8 counts from record 1; MOBI6 may declare a
        // different first record, but record 1 is what these files use.
        const chunks = [];
        let total = 0;
        for (let n = 1; n <= recordCount && n < records.length; n += 1) {
            let rec = records[n];
            if (overlap > 0 && rec.length > overlap) rec = rec.subarray(overlap);
            let decoded;
            if (compression === 2) {
                decoded = palmdocDecompress(rec, overlap);
            } else if (compression === 1) {
                decoded = rec;
            } else {
                throw new Error(`不支持的 AZW3 压缩方式：${compression}`);
            }
            chunks.push(decoded);
            total += decoded.length;
            if (total >= textLength && textLength > 0) break;
        }

        let htmlBytes = new Uint8Array(total);
        let pos = 0;
        for (const chunk of chunks) {
            htmlBytes.set(chunk, pos);
            pos += chunk.length;
        }
        if (textLength > 0 && htmlBytes.length > textLength) {
            htmlBytes = htmlBytes.subarray(0, textLength);
        }
        const html = decodeText(htmlBytes, textEncoding);
        const title = meta.title || file.name.replace(/\.[^.]+$/, "") || "本地电子书";

        // Split on common KF8 chapter/file boundaries, then strip markup.
        const sections = html.split(/<mbp:pagebreak\s*\/?>|(?=<h[1-3]\b)/i).filter(s => s && s.trim());
        const chapters = [];
        for (const section of sections) {
            const content = stripHtml(section);
            if (content) chapters.push({
                title: (section.match(/<h[1-3][^>]*>([\s\S]*?)<\/h[1-3]>/i) || [])[1]
                    ? stripHtml(section.match(/<h[1-3][^>]*>([\s\S]*?)<\/h[1-3]>/i)[1]).slice(0, 60)
                    : `第 ${chapters.length + 1} 节`,
                content,
            });
        }
        if (!chapters.length) throw new Error("AZW3 中没有可读取的正文");
        return { title, author: meta.author, chapters };
    }

    root.TomatoReaderAZW3 = Object.freeze({ parseAzw3, palmdocDecompress });
})(window);
