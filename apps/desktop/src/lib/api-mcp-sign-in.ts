/**
 * Signing in to a remote MCP server with the browser (aai-mcp `oauth/`,
 * aai-app `extensions/mcp_sign_in.rs`). Tokens never reach the front end.
 * The service's name and its scopes are the server's claims: untrusted text.
 */
import { call, type IsoDateTime } from "./api";
import type { McpServerId } from "./api-extensions";

export type SignInState = "signed_in" | "needs_more_access" | "ended";

export interface SignInStatus {
  state: SignInState;
  issuer: string;
  scopes: string[];
  missing_scopes: string[];
  signed_in_by: string;
  signed_in_at: IsoDateTime;
}

export interface SignInPlan {
  issuer: string;
  /** Host (and unusual port) of the page the browser opens. It may differ from the issuer's. */
  page_host: string;
  scopes: string[];
  /** The service does not accept unknown apps: the owner registers one there. */
  needs_own_client: boolean;
  own_client_redirect_uri: string;
}

/** An app the owner registered with the service. The secret goes straight to the system's credential store. */
export interface OwnClient {
  id: string;
  secret: string | null;
}

/** What the browser tab says at the end, in the owner's language. */
export interface AnswerPage {
  title: string;
  text: string;
}

export interface SignOutReport {
  issuer: string;
  revocation: "revoked" | "not_offered" | "failed" | "nothing_to_revoke";
}

export const mcpSignInApi = {
  plan: (id: McpServerId) => call<SignInPlan>("mcp_sign_in_plan", { id }),
  /** Resolves when the owner finished in the browser, cancelled or took too long. */
  signIn: (id: McpServerId, { issuer, page_host: pageHost }: SignInPlan, ownClient: OwnClient | null, page: AnswerPage) => call<SignInStatus>("mcp_sign_in", { id, issuer, pageHost, ownClient, page }),
  cancel: (id: McpServerId) => call<null>("mcp_sign_in_cancel", { id }),
  signOut: (id: McpServerId) => call<SignOutReport | null>("mcp_sign_out", { id }),
} as const;

/** The host of a service's address, for a short label; the whole text when it is no address. */
export function issuerHost(issuer: string): string {
  try {
    return new URL(issuer).host || issuer;
  } catch {
    return issuer;
  }
}
