// Encoding detection adapted from Sortsys legacy.ts (see legacy.ts).
import { gaeb90, gaeb2000 } from "./legacy";
import { gaebXml } from "./xml";

const CP850 =
  "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜø£Ø×ƒáíóúñÑªº¿®¬½¼¡«»░▒▓│┤ÁÂÀ©╣║╗╝¢¥┐└┴┬├─┼ãÃ╚╔╩╦╠═╬¤ðÐÊËÈıÍÎÏ┘┌█▄¦Ì▀ÓßÔÒõÕµþÞÚÛÙýÝ¯´\xad±‗¾¶§÷¸°¨·¹³²■\xa0";

function decode(bytes: Uint8Array) {
  if (bytes[0] === 0xff && bytes[1] === 0xfe)
    return new TextDecoder("utf-16le").decode(bytes);
  if (bytes[0] === 0xfe && bytes[1] === 0xff)
    return new TextDecoder("utf-16be").decode(bytes);
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    const text = new TextDecoder("windows-1252").decode(bytes);
    if (/^\s*</.test(text)) {
      if (
        !/^\s*<\?xml[^?]*encoding\s*=\s*['"](?:iso-8859-1|windows-1252)['"]/i.test(
          text,
        )
      )
        throw new Error("invalid-encoding");
      return text;
    }
    if (
      !/\[Zeichensatz\]\s*(?:OEM|DOS|CP850)/i.test(text) &&
      !/[\u0081\u008d\u008f\u0090\u009d]/.test(text)
    )
      return text;
    let result = "";
    for (let offset = 0; offset < bytes.length; offset += 8192)
      result += Array.from(bytes.subarray(offset, offset + 8192), (byte) =>
        byte < 128 ? String.fromCharCode(byte) : CP850[byte - 128],
      ).join("");
    return result;
  }
}

export function readGaeb(bytes: Uint8Array) {
  const text = decode(bytes);
  if (/^\s*</.test(text)) return gaebXml(text);
  if (/^\s*#begin\[GAEB\]/i.test(text)) return gaeb2000(text);
  return gaeb90(text);
}
