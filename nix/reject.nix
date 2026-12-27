discard: builtins.concatMap (item: if discard item then [] else [ item ])
