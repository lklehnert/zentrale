import { Fragment, type ReactNode } from "react";

// The GAEB text vocabulary resembles HTML, but the file is untrusted. Never
// mount source nodes, spread their attributes, or resolve linked resources.
function render(node: Node, depth: number): ReactNode {
  if (
    node.nodeType === Node.TEXT_NODE ||
    node.nodeType === Node.CDATA_SECTION_NODE
  )
    return node.nodeValue;
  if (!(node instanceof Element) || depth > 40) return null;
  const tag = node.localName.toLowerCase();
  if (["style", "script", "object", "attachment", "iframe"].includes(tag))
    return null;
  if (tag === "image") {
    const mime = node.getAttribute("Type")?.toLowerCase();
    const data = node.textContent?.replace(/\s+/g, "");
    if (
      mime &&
      /^image\/(?:png|jpeg|webp|gif)$/.test(mime) &&
      node.getAttribute("Encoding")?.toLowerCase() === "base64" &&
      data &&
      data.length <= 14 * 1024 * 1024 &&
      /^[a-z\d+/]+=*$/i.test(data)
    ) {
      return (
        <img
          alt={node.getAttribute("Alt") ?? ""}
          src={"data:" + mime + ";base64," + data}
          loading="lazy"
          decoding="async"
          className="my-2 max-h-80 max-w-full object-contain"
        />
      );
    }
    return null;
  }
  if (tag === "br") return <br />;
  const children = Array.from(node.childNodes, (n, i) => (
    <Fragment key={i}>{render(n, depth + 1)}</Fragment>
  ));
  switch (tag) {
    case "p":
      return <p className="not-first:mt-1.5">{children}</p>;
    case "ol":
      return <ol className="list-decimal pl-5">{children}</ol>;
    case "ul":
      return <ul className="list-disc pl-5">{children}</ul>;
    case "li":
      return <li>{children}</li>;
    case "table":
      return (
        <div className="my-2 max-w-full overflow-auto">
          <table className="border-collapse text-left text-xs">
            {children}
          </table>
        </div>
      );
    case "thead":
      return <thead>{children}</thead>;
    case "tbody":
      return <tbody>{children}</tbody>;
    case "tr":
      return <tr>{children}</tr>;
    case "th":
      return <th className="border border-border p-2">{children}</th>;
    case "td":
      return <td className="border border-border p-2">{children}</td>;
    case "sup":
      return <sup>{children}</sup>;
    case "sub":
      return <sub>{children}</sub>;
    case "strong":
    case "b":
      return <strong>{children}</strong>;
    case "em":
    case "i":
      return <em>{children}</em>;
    case "u":
      return <u>{children}</u>;
    case "span": {
      const style = node.getAttribute("style") ?? "";
      const bold = /font-weight:\s*(?:bold|[6-9]00)/i.test(style);
      const italic = /font-style:\s*italic/i.test(style);
      const underline = /text-decoration:\s*underline/i.test(style);
      return (
        <span
          className={[
            bold && "font-bold",
            italic && "italic",
            underline && "underline",
          ]
            .filter(Boolean)
            .join(" ")}
        >
          {children}
        </span>
      );
    }
    default:
      return children;
  }
}

export function RichText({ content }: { content: string | Element }) {
  return typeof content === "string" ? (
    <div className="whitespace-pre-line">{content}</div>
  ) : (
    render(content, 0)
  );
}
