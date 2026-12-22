/**
 * What an app without a bundled logo shows: a plain icon of what it does (an envelope for mail,
 * a cylinder for a database). They are general icons on purpose. Never pick one because it
 * resembles the owner's logo: that is the logo docs/integrations/LOGOS.md says we may not show.
 *
 * An app that is not listed gets its category's icon, so a new entry in apps.json needs nothing here.
 */
import {
  AlarmClock, AppWindow, Bell, BookMarked, BookOpen, Bot, Braces, Briefcase, Bug, Calendar, CalendarCheck, ChartColumn, ChartLine, ChartPie,
  CircleDollarSign, ClipboardList, Cloud, Code, Compass, Contact, CreditCard, Database, DatabaseZap, FileCode, FilePen, FileText, Filter, FlaskConical, FolderOpen, Gauge, GitMerge,
  Globe, GraduationCap, Handshake, Headset, Highlighter, Kanban, Landmark, Languages, LayoutTemplate, Library, ListChecks, ListTodo, Mail, MailCheck,
  Map as MapIcon, Megaphone, MessageCircle, MessagesSquare, Mic, MousePointerClick, NotebookPen, Palette, PenTool, Phone, Plane, Plug, Receipt, Rocket, Search, SearchCode, Send,
  Server, ServerCog, ShoppingCart, Shapes, Smartphone, Sparkles, SquareCheckBig, Store, Table, Target, TextSearch, ToggleRight, TrendingUp, Users, Workflow, Wrench, Zap,
  type LucideIcon,
} from "lucide-react";
import type { AppCategory } from "@/lib/api-apps";

const CATEGORY: Record<AppCategory, LucideIcon> = {
  productivity: SquareCheckBig,
  documents: FileText,
  design: Palette,
  research: Search,
  data: ChartColumn,
  automation: Workflow,
  coding: Code,
  hosting: Server,
  communication: MessagesSquare,
  customers: Users,
  marketing: Megaphone,
  finance: CircleDollarSign,
  other: Shapes,
};

const APP: Record<string, LucideIcon> = {
  // AmericanAI's own
  "discord-bot": Bot,
  "discord-updates": Bell,
  // Mail, chat, meetings
  gmail: Mail,
  resend: Send,
  mailgun: MailCheck,
  mailerlite: Mail,
  "customer-io": Target,
  slack: MessageCircle,
  telnyx: Phone,
  fireflies: Mic,
  granola: NotebookPen,
  // Time and tasks
  "google-calendar": Calendar,
  calendly: CalendarCheck,
  time: AlarmClock,
  linear: ListChecks,
  asana: ListTodo,
  monday: Kanban,
  clickup: SquareCheckBig,
  airtable: Table,
  tally: ClipboardList,
  typeform: ClipboardList,
  jotform: ClipboardList,
  // Documents
  notion: NotebookPen,
  "google-drive": FolderOpen,
  markitdown: FileCode,
  deepl: Languages,
  sanity: FilePen,
  "wordpress-com": LayoutTemplate,
  // Design
  lucid: Workflow,
  miro: PenTool,
  webflow: AppWindow,
  wix: LayoutTemplate,
  // Research and the web
  "web-fetch": Globe,
  exa: TextSearch,
  firecrawl: Globe,
  jina: BookOpen,
  perplexity: Sparkles,
  tavily: Compass,
  consensus: GraduationCap,
  raindrop: BookMarked,
  readwise: Highlighter,
  wikidata: Library,
  "bright-data": Filter,
  // Data
  "data-gouv-fr": Landmark,
  motherduck: Database,
  clickhouse: DatabaseZap,
  grafana: Gauge,
  datadog: Gauge,
  honeycomb: ChartLine,
  amplitude: ChartPie,
  mixpanel: TrendingUp,
  ahrefs: TrendingUp,
  // Coding
  "grep-code-search": SearchCode,
  "chrome-devtools": Wrench,
  gitlab: GitMerge,
  forgejo: GitMerge,
  sentry: Bug,
  circleci: FlaskConical,
  launchdarkly: ToggleRight,
  expo: Smartphone,
  postman: Braces,
  "shopify-dev": BookOpen,
  deepwiki: BookOpen,
  "microsoft-learn": BookOpen,
  "cloudflare-docs": BookOpen,
  "aws-knowledge": BookOpen,
  "astro-docs": BookOpen,
  "nuxt-docs": BookOpen,
  "openai-docs": BookOpen,
  context7: BookOpen,
  // Hosting
  cloudflare: Globe,
  heroku: Cloud,
  railway: Rocket,
  render: ServerCog,
  planetscale: Database,
  mongodb: Database,
  prisma: Database,
  qdrant: TextSearch,
  upstash: DatabaseZap,
  // Automation
  playwright: MousePointerClick,
  zapier: Zap,
  make: Plug,
  // Customers and money
  hubspot: Contact,
  intercom: Headset,
  plain: Headset,
  stripe: CreditCard,
  square: ShoppingCart,
  polar: Store,
  xero: Receipt,
  mercury: Briefcase,
  brevo: Handshake,
  // Other
  "kiwi-flights": Plane,
  mapbox: MapIcon,
};

export function appGlyph(id: string, category: AppCategory): LucideIcon {
  if (Object.hasOwn(APP, id)) return APP[id] as LucideIcon;
  return Object.hasOwn(CATEGORY, category) ? CATEGORY[category] : CATEGORY.other;
}

export const LISTED_APPS = Object.keys(APP);
