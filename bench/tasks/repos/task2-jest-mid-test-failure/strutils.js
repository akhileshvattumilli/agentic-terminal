function identity(n) { return n; }

function isPalindromeIgnoreCase(s) {
  const rev = s.split("").reverse().join("");
  return s === rev;
}

module.exports = { identity, isPalindromeIgnoreCase };
