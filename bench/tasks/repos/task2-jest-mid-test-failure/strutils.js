function identity(n) { return n; }

// Returns true if `s` reads the same forwards and backwards, ignoring case.
// BUG: does not lowercase before comparing.
function isPalindromeIgnoreCase(s) {
  const rev = s.split("").reverse().join("");
  return s === rev;
}

module.exports = { identity, isPalindromeIgnoreCase };
