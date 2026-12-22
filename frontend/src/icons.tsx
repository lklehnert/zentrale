import {
  PanelLeft,
  MessageCircle,
  SquarePen,
  Folder,
  Server,
  KeyRound,
  Plug,
  SlidersHorizontal,
  LogOut,
  Ellipsis,
  Plus,
  Copy,
  ArrowLeft,
  ArrowRight,
  Download,
  GitBranch,
  RotateCw,
  CodeXml,
  Info,
  ArrowDown,
  GripVertical,
  ChevronDown,
  FoldVertical,
  UnfoldVertical,
  Check,
  CircleX,
  CircleDot,
  Square,
  Terminal,
  Paperclip,
  File,
  ArrowUp,
  Pin,
  Search,
  Target,
  X,
  type LucideProps,
} from "lucide-react";

const icons = {
  sidebar: PanelLeft,
  chat: MessageCircle,
  compose: SquarePen,
  projects: Folder,
  machines: Server,
  keys: KeyRound,
  providers: Plug,
  settings: SlidersHorizontal,
  logout: LogOut,
  more: Ellipsis,
  plus: Plus,
  copy: Copy,
  back: ArrowLeft,
  arrow: ArrowRight,
  download: Download,
  git: GitBranch,
  refresh: RotateCw,
  code: CodeXml,
  info: Info,
  down: ArrowDown,
  grip: GripVertical,
  chevron: ChevronDown,
  fold: FoldVertical,
  unfold: UnfoldVertical,
  check: Check,
  error: CircleX,
  working: CircleDot,
  stop: Square,
  terminal: Terminal,
  attachment: Paperclip,
  file: File,
  send: ArrowUp,
  pin: Pin,
  search: Search,
  goal: Target,
  close: X,
};

export function Icon({
  name,
  className = "size-[18px]",
  ...props
}: LucideProps & { name: keyof typeof icons }) {
  const Component = icons[name];
  return (
    <Component
      aria-hidden="true"
      strokeWidth={1.75}
      className={`shrink-0 ${className}`}
      {...props}
    />
  );
}
