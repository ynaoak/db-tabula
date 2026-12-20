CREATE TABLE inventory (
    id INT IDENTITY(1,1) NOT NULL,
    sku NVARCHAR(50) NOT NULL,
    quantity INT NOT NULL DEFAULT 0,
    CONSTRAINT pk_inventory PRIMARY KEY (id),
    CONSTRAINT uq_inventory_sku UNIQUE (sku)
);
