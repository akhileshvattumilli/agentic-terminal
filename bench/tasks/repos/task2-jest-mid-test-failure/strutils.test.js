const { isPalindromeIgnoreCase } = require("./strutils");

test("mixed_case_palindrome", () => {
  expect(isPalindromeIgnoreCase("Racecar")).toBe(true);
});
