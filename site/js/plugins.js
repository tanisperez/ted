// The search of the list of plugins. Without JavaScript the whole list shows, with no search.
(function () {
    var box = document.querySelector(".plugin-search");
    var input = box.querySelector("input");
    var plugins = document.querySelectorAll(".plugin");
    var none = document.querySelector(".plugin-none");
    box.hidden = false;

    function filter() {
        var words = input.value.toLowerCase().split(/\s+/).filter(Boolean);
        var found = 0;
        plugins.forEach(function (plugin) {
            var has = words.every(function (word) {
                return plugin.dataset.words.includes(word);
            });
            plugin.hidden = !has;
            found += has ? 1 : 0;
        });
        none.hidden = found > 0;
    }

    input.addEventListener("input", filter);
    filter();
})();
