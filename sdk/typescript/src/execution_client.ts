import type { OxapAuthApi } from "./auth_protocol";
import type { BinaryResolverOptions } from "./binary_resolver";
import type { OxapAgentApi, OxapClientOptions, OxapProviderApi } from "./execution_types";
import type { OxapModelsApi } from "./models_types";

export interface OxapClient {
  auth: OxapAuthApi;
  models: OxapModelsApi;
  agent: OxapAgentModelsApi;
  provider: OxapProviderApi;
  close(): Promise<void>;
}

export interface OxapAgentModelsApi extends OxapAgentApi {
  models: OxapModelsApi;
}

export type CreateOxapClientOptions = OxapClientOptions & {
  command?: string;
  args?: string[];
  cwd?: string;
  env?: NodeJS.ProcessEnv;
  resolver?: BinaryResolverOptions;
  handshakeTimeoutMs?: number;
};
