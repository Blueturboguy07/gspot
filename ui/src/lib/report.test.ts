import { describe, expect, it } from "vitest";
import { headline } from "./report";

describe("Report a Bug", () => {
  it("never takes what a model or a server wrote after the headline of an error", () => {
    expect(headline("model did not return JSON: Dear Anna, about your loan")).toBe("model did not return JSON");
    expect(headline('Error: Ollama error 404 Not Found: {"error":"no model"}')).toBe("Error: Ollama error 404 Not Found");
    expect(headline('API error: {"prompt":"Dear Anna"}')).toBe("API error:");
    expect(headline("Ollama is not reachable")).toBe("Ollama is not reachable");
  });
});

describe("the one-time step about the bug button", () => {
  it("is in the module, with its words", () => {
    expect(PublikReport.stepWords().title).toBe("Found a bug? Have an idea?");
  });
});
