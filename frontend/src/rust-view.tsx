import { useLayoutEffect, useRef, useState } from "react";
import { useQuery } from "./api";
import { useI18n } from "./preferences";
import { loadRust } from "./rust";
import { Failure } from "./ui";

type View = { update(data: string, error: string): void; free(): void };

type Props = {
  view: "UsageDashboard" | "ModelBrowser";
  source?: string;
  edit?: (model: string) => void;
};

export function RustView(props: Props) {
  const { locale } = useI18n();
  return (
    <LiveView
      key={JSON.stringify([props.view, props.source, locale])}
      {...props}
    />
  );
}

function LiveView({ view: component, source, edit }: Props) {
  const panel = useRef<HTMLDivElement>(null);
  const view = useRef<View | null>(null);
  const [request, setRequest] = useState({ query: "", variables: {} });
  const [failure, setFailure] = useState("");
  const { data, error, retry } = useQuery(request.query, request.variables, {
    enabled: !!request.query,
  });
  useLayoutEffect(() => {
    let active = true;
    void loadRust()
      .then((rust) => {
        if (!active) return;
        let key = "";
        view.current = new rust[component](
          panel.current,
          (query: string, args: string) => {
            if (key === args) retry();
            setRequest({ query, variables: JSON.parse(args) });
            key = args;
          },
          source,
          edit,
        );
      })
      .catch((err) => {
        if (active) setFailure(String(err));
      });
    return () => {
      active = false;
      view.current?.free();
      view.current = null;
    };
  }, []);
  useLayoutEffect(() => {
    if (data || error)
      view.current?.update(JSON.stringify(data ?? null), error);
  }, [data, error, request]);
  return (
    <>
      <link rel="stylesheet" href="/app/panel.css" />
      <Failure message={failure} />
      <div ref={panel} />
    </>
  );
}
