import { describe, expect, test } from "vitest";

import { claudeCodeCommand, mcpEndpoint } from "../setup-snippet";

describe("setup snippet", () => {
  test("uses the page's address unless the build names an API address", () => {
    expect(mcpEndpoint(undefined, "https://isk.example")).toBe("https://isk.example/api/mcp");
    expect(mcpEndpoint("", "https://isk.example")).toBe("https://isk.example/api/mcp");
    expect(mcpEndpoint("https://api.example/", "https://isk.example")).toBe("https://api.example/api/mcp");
  });

  test("is one command, with the header last", () => {
    expect(claudeCodeCommand("https://isk.example/api/mcp", "iskw_abc")).toBe(
      'claude mcp add --transport http --scope user isk-works https://isk.example/api/mcp --header "Authorization: Bearer iskw_abc"',
    );
  });
});
