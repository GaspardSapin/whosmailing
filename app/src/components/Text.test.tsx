import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Text } from "./Text";

describe("<Text>", () => {
  it("wraps untrusted text in a bdi with the isolate class", () => {
    const { container } = render(<Text>hello</Text>);
    const bdi = container.querySelector("bdi");
    expect(bdi).not.toBeNull();
    expect(bdi?.textContent).toBe("hello");
    expect(bdi?.className).toMatch(/text/);
  });

  it("renders markup as literal text, never as elements", () => {
    const hostile = "<img src=x onerror=alert(1)><script>alert(1)</script>";
    const { container } = render(<Text>{hostile}</Text>);
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("script")).toBeNull();
    expect(container.textContent).toBe(hostile);
  });

  it("keeps bidi controls inside the isolated element", () => {
    const rlo = "abc\u202Edef";
    const { container } = render(
      <p>
        before <Text>{rlo}</Text> after
      </p>,
    );
    expect(container.querySelectorAll("bdi")).toHaveLength(1);
    expect(container.querySelector("bdi")?.textContent).toBe(rlo);
  });

  it("handles a 1 MiB label", () => {
    const big = "x".repeat(1024 * 1024);
    const { container } = render(<Text>{big}</Text>);
    expect(container.textContent).toHaveLength(big.length);
    expect(container.querySelector("img")).toBeNull();
  });

  it("merges a class name", () => {
    const { container } = render(<Text className="extra">a</Text>);
    expect(container.querySelector("bdi")?.className).toContain("extra");
  });
});

describe("<Text> direction", () => {
  const rtlAddress = "\u05d0paypal.com\u05d1@evil.net"; // Hebrew letters around a Latin local part

  it("defaults to auto and accepts ltr", () => {
    const { container, rerender } = render(<Text>name</Text>);
    expect(container.querySelector("bdi")).toHaveAttribute("dir", "auto");
    rerender(<Text dir="ltr">x@y.z</Text>);
    expect(container.querySelector("bdi")).toHaveAttribute("dir", "ltr");
  });

  it("keeps the logical order of an address with RTL letters in an ltr isolate", () => {
    const { container } = render(
      <p>
        <Text dir="ltr">{rtlAddress}</Text>
      </p>,
    );
    const bdi = container.querySelector("bdi");
    expect(bdi?.textContent).toBe(rtlAddress);
    expect(bdi?.textContent?.endsWith("@evil.net")).toBe(true);
    expect(bdi).toHaveAttribute("dir", "ltr");
    expect(bdi?.className).toMatch(/text/); // unicode-bidi: isolate comes from the class
  });
});
