# Predicting dictionary choices from minified JavaScript

The new CPU search saved **10 bytes across the six games** at `-O2`. It improved four ZIPs and reproduced the previous ZIPs byte for byte on the other two. The earlier prototype still found smaller ZIPs on Unicorn Mining Co and Tiny Yurts.

| Game | Previous CPU | Earlier prototype | New CPU | Change from previous CPU | New entry |
| --- | ---: | ---: | ---: | ---: | --- |
| Unicorn Mining Co | 11,762 B | 11,757 B | 11,761 B | −1 B | `new` followed by a space |
| Tiny Yurts | 10,805 B | 10,803 B | 10,804 B | −1 B | `let` followed by a space |
| 20461 Dioretsa | 9,186 B | 9,191 B | 9,182 B | −4 B | `Math.` |
| Dante | 10,513 B | 10,515 B | 10,509 B | −4 B | `let` followed by a space |
| 13th Floor | 11,125 B | 11,125 B | 11,125 B | 0 B | No dictionary |
| Spectral Horn | 10,618 B | 10,618 B | 10,618 B | 0 B | No dictionary |
| **Total** | **64,009 B** | **64,009 B** | **63,999 B** | **−10 B** | |

We used the [six pinned games](README.md#examples), the regular decoder, automatic threading and 1,024 MB of decoder memory on the same Ryzen 7 5800X3D. Each Unicorn Mining Co result comes from the median-time build of five fresh runs. All five new builds produced 11,761 bytes in 19.67–19.77 seconds. The other five games had one fresh build each per version. A timed search can fit different numbers of trials. For example, one development build on Dioretsa also picked `===` and reached 9,180 bytes. The table uses the [release measurements](README.md#other-games-at-o2).

## Separating dictionary effects from model tuning

We compared the earlier dictionary search prototype with the previous regular `-O2` on the six pinned inputs. All sizes below are complete ZIPs. The prototype changed both the dictionary and the model, including its selectors, count limits and learning rate. To separate those effects, we swapped only the dictionary order and abbreviation count, holding the other parameters and rANS offset fixed within each pair of columns.

| Game | Regular model, regular dictionary | Regular model, prototype dictionary | Prototype model, regular dictionary | Prototype model, prototype dictionary |
| --- | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 11,762 B | 11,764 B | 11,764 B | 11,757 B |
| Tiny Yurts | 10,805 B | 10,806 B | 10,809 B | 10,803 B |
| 20461 Dioretsa | 9,186 B | 9,195 B | 9,192 B | 9,191 B |
| Dante | 10,513 B | 10,519 B | 10,520 B | 10,515 B |
| 13th Floor | 11,125 B | 11,125 B | 11,125 B | 11,125 B |
| Spectral Horn | 10,618 B | 10,618 B | 10,618 B | 10,618 B |

The four changes cancel by coincidence. Each game gets its own search. On the two winners, the prototype used the same effective entries as the regular build. The order changed which markers shared high bits, altering the prediction stream. Moving just the prototype dictionary to the regular model made both ZIPs larger.

We isolated the membership changes on the two regressions by keeping the other markers in their original order. On Dioretsa, replacing `constructor` with `translate` cost 5 bytes, replacing it with `beginPath` cost 6, and using both together cost 14 in either order. On Dante, replacing `length` with `for` cost 5 bytes. Retuning recovered some of the loss on both games.

We also held the regular model fixed and removed the dictionary, or assigned markers in descending order of estimated source bytes saved. The eight-entry column uses the first eight ranked words. The sorted column keeps the regular winner's effective entries and sorts them by rank. A word may disappear if an earlier substitution consumes its matches.

| Game | Normalized source | Active markers | No dictionary | Eight entries | Sorted | Regular winner |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Unicorn Mining Co | 42,614 B | 25 | 11,904 B | 11,869 B | 11,797 B | 11,762 B |
| Tiny Yurts | 69,862 B | 31 | 11,011 B | 10,944 B | 10,835 B | 10,805 B |
| 20461 Dioretsa | 40,053 B | 31 | 9,323 B | 9,265 B | 9,237 B | 9,186 B |
| Dante | 37,196 B | 10 | 10,588 B | 10,537 B | 10,520 B | 10,513 B |
| 13th Floor | 43,505 B | 0 | 11,125 B | 11,160 B | — | 11,125 B |
| Spectral Horn | 31,270 B | 0 | 10,618 B | 10,682 B | — | 10,618 B |

## What differs in the six inputs

We used Acorn to count tokens in the minified input and Rustroller to count non-overlapping matches in its normalized byte stream. The latter can include parts of identifiers and strings. The observations below are specific to these inputs.

**Unicorn Mining Co** has 450 `let` and 390 `=>` tokens. Both orders used four punctuation pairs alongside 21 words. Both reduced the input to 36,495 bytes. Changing the order and model together saved 5 bytes. Even a less frequent sequence can help here. All 27 occurrences of `new` had a following space.

**Tiny Yurts** has 302 `setAttribute` and 537 `style` tokens. Both dictionaries packed the DOM and style vocabulary into a 50,319-byte stream. Changing the order alone under the prototype's model saved 6 bytes. A space followed 238 of the 243 normalized matches of `let`.

**20461 Dioretsa** has 764 `this` and 230 `context` tokens. The prototype lost `constructor`, added `translate` and `beginPath` and reordered the markers. This shortened the substituted stream by 98 bytes but cost 9 ZIP bytes under the regular model. All 130 matches of `Math` were followed by a period. A third equals sign followed 78 of the 126 non-overlapping matches of `==`.

**Dante** has 245 `translate`, 179 `scale` and 75 `rotate` tokens, plus 3,363 numeric literals. Ten markers worked well. Taking the first 32 ranked words instead produced 10,596 bytes, 8 more than using no dictionary. The prototype exchanged `length` for `for` and reordered the markers. Its stream was 31 bytes shorter but its ZIP was 2 bytes larger. A space followed 83 of 84 matches of `let`.

**13th Floor** has 414 `this` and 322 `new` tokens. All 322 matches of `new` had a following space. Even so, the best single-entry ZIP in a separate fragment search was 11,142 bytes, 17 more than leaving the dictionary empty. The eight-word dictionary reduced the input by 4,321 bytes but left estimated prediction loss almost unchanged. It still had to carry the decoder's expansion loop.

**Spectral Horn** has 8,591 bytes of string, template and regular expression tokens, including one 5,982-byte token. Eight ranked words removed just 1,203 input bytes and increased prediction loss. The best single-entry ZIP in the fragment search was 10,644 bytes, 26 more than the empty dictionary. Both this game and 13th Floor started without markers, so the earlier prototype skipped its dictionary loop.

## Choosing what to extend

The regular CPU search now keeps the tuned model and tests one-byte extensions of its word and punctuation vocabulary. A following byte qualifies if it occurs at least four times and follows at least half the non-overlapping matches with a successor. A qualified sequence can replace its existing stem in place or use a spare marker. The search skips this step if the tuned model uses no dictionary.

To check that decision, we forced the first 1, 2, 4, 8, 12, 16, 24 and 32 qualifying extensions into the two empty dictionaries, in stem rank order. Even the best of these batches added 95 bytes on 13th Floor and 29 on Spectral Horn. In the four games with dictionaries, we reversed just the winning extension while keeping the final model and rANS offset fixed. Returning to the shorter stem cost 4 bytes on Unicorn Mining Co, 3 on Tiny Yurts and 7 each on Dioretsa and Dante. Those costs differ from the overall gains because the previous search could choose different parameters.

For a word already in the dictionary, each match of the extension saves one byte. Each missed match loses the original word's saving, and the dictionary header grows by one byte. For Tiny Yurts, replacing `let` by `let` plus a space saved 238 bytes, lost 10 on five missed matches and spent 1 on the header. That made the prediction stream 227 bytes shorter but saved just 1 ZIP byte. In Dante the same calculation gives 83 − 2 − 1 = 80 fewer input bytes and the ZIP shrank by 4 bytes.

The source determines which trials to propose. Rustroller predicts each revised stream once for ranking, takes up to 16 by prediction loss and checks complete ZIPs, including alternative rANS offsets. A smaller ZIP can seed a second round. The same step runs before the wider CPU search at `-OO`. These measurements cover the six games used to develop the rule. They do not establish a globally optimal dictionary or predict a win on a different game.
